@preconcurrency import AVFoundation
import Foundation
import JargonCore
import os

/// Truthful state of the background audio session.
public enum ArmStatus: Equatable, Sendable {
    case disarmed
    case arming
    /// Engine running, tap installed, buffers discarded until `begin`.
    case armed
    /// The system took the microphone (phone call, Siri, another app). Waiting for it to end.
    case interrupted(String)
    /// Restarting the engine after a route change, configuration change or interruption end.
    case recovering
    /// Recovery failed. The session needs `arm()` again (needs the app in front).
    case lost(String)
}

enum RouteChangeKind: Equatable, Sendable {
    case deviceAdded, deviceRemoved, categoryChanged, noSuitableRoute, other
}

/// Platform-neutral events from the audio stack.
enum CaptureEvent: Equatable, Sendable {
    case interruptionBegan(String)
    case interruptionEnded(shouldResume: Bool)
    case configurationChanged
    case routeChanged(RouteChangeKind)
    case mediaServicesLost
    case mediaServicesReset
}

enum RecoveryAction: Equatable {
    case none
    case markInterrupted(String)
    case restart
    case rebuild
    case lose(String)
}

/// Pure decision table: what to do about an audio-stack event given the current status.
enum ArmRecoveryPolicy {
    static func action(for event: CaptureEvent, status: ArmStatus) -> RecoveryAction {
        switch status {
        case .disarmed, .arming, .lost: return .none
        case .armed, .interrupted, .recovering: break
        }
        switch event {
        case .interruptionBegan(let reason):
            return .markInterrupted(reason)
        case .interruptionEnded:
            // A deliberate hold session: try to resume whether or not the system says it should.
            return .restart
        case .configurationChanged:
            // While interrupted the engine cannot run; the interruption end will restart it.
            if case .interrupted = status { return .none }
            return .restart
        case .routeChanged(let kind):
            switch kind {
            case .noSuitableRoute: return .lose("No microphone is available.")
            case .categoryChanged:
                if case .interrupted = status { return .none }
                return .restart
            case .deviceAdded, .deviceRemoved, .other:
                return .none  // the engine configuration change that follows does the restart
            }
        case .mediaServicesLost:
            return .markInterrupted("Audio services restarted.")
        case .mediaServicesReset:
            return .rebuild
        }
    }
}

/// Owns the microphone hardware path: audio session, engine, tap.
/// Session activation and engine setup can block for seconds (the Simulator's input goes
/// through the host's CoreAudio and a pending macOS microphone prompt stalls it, and on
/// device a call or route change can too), so they are `async` and never run on the main actor.
@MainActor
protocol AudioCapture: AnyObject, Sendable {
    var onEvent: (@MainActor (CaptureEvent) -> Void)? { get set }
    /// Name of the active input (for example "AirPods Pro"), when known.
    var inputRouteName: String? { get }
    /// Configure and activate the session, start the engine with a tap feeding `router`.
    func start(router: BufferRouter) async throws
    /// Re-activate the session and restart the engine, re-reading the input format.
    func restart() async throws
    /// Throw the engine away and rebuild from scratch (media services reset).
    func rebuild() async throws
    /// Stop the engine and deactivate the session. Queued behind any setup still running.
    func stop() async
}

#if os(iOS)

/// Owns `AVAudioEngine` and every blocking audio-session call on its own executor.
actor AudioWorker {
    private var engine = AVAudioEngine()
    private var router: BufferRouter?
    private var engineObserver: NSObjectProtocol?
    private var onConfigChange: (@Sendable () -> Void)?
    private let log = Logger(subsystem: "com.jargon.ios", category: "speech.capture")

    func start(router: BufferRouter, onConfigChange: @escaping @Sendable () -> Void) throws {
        self.router = router
        self.onConfigChange = onConfigChange
        engine = AVAudioEngine()
        try activateSession()
        try startEngine()
        observeEngine()
    }

    func restart() throws {
        stopEngineOnly()
        try activateSession()
        try startEngine()
    }

    func rebuild() throws {
        stopEngineOnly()
        engine = AVAudioEngine()
        try activateSession()
        try startEngine()
        observeEngine()
    }

    func stop() {
        if let engineObserver { NotificationCenter.default.removeObserver(engineObserver) }
        engineObserver = nil
        stopEngineOnly()
        router = nil
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }

    /// `.playAndRecord` + `.mixWithOthers` + `.defaultToSpeaker` keeps the user's music
    /// playing (on the speaker, not the earpiece) while Jargon holds the microphone.
    /// `.default` mode keeps the system gain control that makes speech usable at arm's length.
    /// The session is activated before the engine's `inputNode` is touched.
    private func activateSession() throws {
        let session = AVAudioSession.sharedInstance()
        do {
            try session.setCategory(
                .playAndRecord, mode: .default,
                options: [.mixWithOthers, .defaultToSpeaker, .allowBluetoothHFP, .allowBluetoothA2DP])
            try session.setActive(true)
        } catch {
            throw SpeechError.audioSession(Self.explain(error))
        }
        guard session.isInputAvailable else {
            throw SpeechError.audioSession("No microphone is available.")
        }
    }

    private func startEngine() throws {
        guard let router else { throw SpeechError.audioSession("Capture was not configured.") }
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw SpeechError.audioSession("The microphone reported no usable audio format.")
        }
        input.removeTap(onBus: 0)
        Self.installTap(on: input, format: format, router: router)
        engine.prepare()
        do { try engine.start() } catch { throw SpeechError.audioSession(Self.explain(error)) }
        log.info("engine started, input \(format.sampleRate, privacy: .public) Hz x\(format.channelCount, privacy: .public)")
    }

    private func stopEngineOnly() {
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
    }

    private func observeEngine() {
        if let engineObserver { NotificationCenter.default.removeObserver(engineObserver) }
        let callback = onConfigChange
        engineObserver = NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil) { _ in
            callback?()
        }
    }

    /// Must be nonisolated: the tap block runs on an audio thread.
    private nonisolated static func installTap(on node: AVAudioInputNode, format: AVAudioFormat, router: BufferRouter) {
        node.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            router.handle(buffer)
        }
    }

    private static func explain(_ error: Error) -> String {
        let ns = error as NSError
        switch ns.code {
        case AVAudioSession.ErrorCode.cannotStartRecording.rawValue:
            return "Jargon can only start the microphone while it is in front. Open Jargon and tap Start session."
        case AVAudioSession.ErrorCode.insufficientPriority.rawValue:
            return "Another app or call is using the microphone."
        case AVAudioSession.ErrorCode.isBusy.rawValue:
            return "The microphone is busy."
        default:
            return ns.localizedDescription
        }
    }
}

@MainActor
final class SessionAudioCapture: AudioCapture {
    var onEvent: (@MainActor (CaptureEvent) -> Void)?
    private let worker = AudioWorker()
    private var sessionObservers: [NSObjectProtocol] = []

    var inputRouteName: String? {
        AVAudioSession.sharedInstance().currentRoute.inputs.first?.portName
    }

    func start(router: BufferRouter) async throws {
        observeSession()
        try await worker.start(router: router) { [weak self] in
            Task { @MainActor in self?.onEvent?(.configurationChanged) }
        }
    }

    func restart() async throws { try await worker.restart() }
    func rebuild() async throws { try await worker.rebuild() }

    func stop() async {
        removeSessionObservers()
        await worker.stop()
    }

    // MARK: Notifications

    private func observeSession() {
        removeSessionObservers()
        let session = AVAudioSession.sharedInstance()
        let center = NotificationCenter.default
        sessionObservers.append(
            center.addObserver(forName: AVAudioSession.interruptionNotification, object: session, queue: .main) { [weak self] note in
                let info = note.userInfo
                let typeRaw = info?[AVAudioSessionInterruptionTypeKey] as? UInt
                let optionsRaw = info?[AVAudioSessionInterruptionOptionKey] as? UInt ?? 0
                let reasonRaw = info?[AVAudioSessionInterruptionReasonKey] as? UInt
                MainActor.assumeIsolated {
                    guard let typeRaw, let type = AVAudioSession.InterruptionType(rawValue: typeRaw) else { return }
                    switch type {
                    case .began:
                        self?.onEvent?(.interruptionBegan(Self.describe(reasonRaw)))
                    case .ended:
                        let resume = AVAudioSession.InterruptionOptions(rawValue: optionsRaw).contains(.shouldResume)
                        self?.onEvent?(.interruptionEnded(shouldResume: resume))
                    @unknown default: break
                    }
                }
            })
        sessionObservers.append(
            center.addObserver(forName: AVAudioSession.routeChangeNotification, object: session, queue: .main) { [weak self] note in
                let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt
                MainActor.assumeIsolated {
                    let kind: RouteChangeKind
                    switch raw.flatMap(AVAudioSession.RouteChangeReason.init(rawValue:)) {
                    case .newDeviceAvailable: kind = .deviceAdded
                    case .oldDeviceUnavailable: kind = .deviceRemoved
                    case .categoryChange: kind = .categoryChanged
                    case .noSuitableRouteForCategory: kind = .noSuitableRoute
                    default: kind = .other
                    }
                    self?.onEvent?(.routeChanged(kind))
                }
            })
        sessionObservers.append(
            center.addObserver(forName: AVAudioSession.mediaServicesWereLostNotification, object: session, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.onEvent?(.mediaServicesLost) }
            })
        sessionObservers.append(
            center.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: session, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.onEvent?(.mediaServicesReset) }
            })
    }

    private func removeSessionObservers() {
        sessionObservers.forEach(NotificationCenter.default.removeObserver)
        sessionObservers.removeAll()
    }

    private static func describe(_ raw: UInt?) -> String {
        guard let raw, let reason = AVAudioSession.InterruptionReason(rawValue: raw) else {
            return "Audio was interrupted (a call, Siri or another app)."
        }
        switch reason {
        case .builtInMicMuted: return "The built-in microphone is muted."
        case .routeDisconnected: return "The audio device was disconnected."
        default: return "Audio was interrupted (a call, Siri or another app)."
        }
    }
}
#endif

/// Used where there is no microphone path (macOS test host). Never reports success.
@MainActor
final class UnavailableAudioCapture: AudioCapture {
    var onEvent: (@MainActor (CaptureEvent) -> Void)?
    var inputRouteName: String? { nil }
    func start(router: BufferRouter) async throws { throw SpeechError.unavailable("Microphone capture is only available on iPhone.") }
    func restart() async throws { throw SpeechError.unavailable("Microphone capture is only available on iPhone.") }
    func rebuild() async throws { throw SpeechError.unavailable("Microphone capture is only available on iPhone.") }
    func stop() async {}
}
