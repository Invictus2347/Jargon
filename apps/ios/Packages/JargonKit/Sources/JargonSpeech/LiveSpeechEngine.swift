@preconcurrency import AVFoundation
import Foundation
import JargonCore
import os
@preconcurrency import Speech

/// Microphone and on-device speech for Jargon for iPhone.
///
/// Lifecycle:
/// - `arm()` asks for permissions (foreground only), activates the background audio
///   session, starts `AVAudioEngine` with an input tap. Buffers are dropped until `begin`.
/// - `begin` attaches an utterance sink to the tap immediately (pre-roll is queued, not
///   lost) and starts a recognition backend: SpeechAnalyzer, else on-device SFSpeechRecognizer.
/// - `finish` ends the audio, finalizes the recognizer and returns its text, or throws.
///   It never returns text the recognizer did not produce.
/// - Interruptions, route changes and media-services resets are tracked in `status`
///   and recovered; if recovery fails the status becomes `.lost` and `isArmed` is false.
@MainActor
public final class LiveSpeechEngine: SpeechEngine {
    // MARK: Observable state

    public private(set) var status: ArmStatus = .disarmed {
        didSet {
            guard status != oldValue else { return }
            log.info("status \(String(describing: self.status), privacy: .public)")
            onStatusChange?(status)
        }
    }
    /// True only while the engine is running and the tap is delivering (or discarding) audio.
    public var isArmed: Bool { status == .armed }
    /// Locale checked before lighting the mic; the session sets it from settings.
    public var armLocale: Locale = .current
    /// Mapping vocabulary the next utterance will most likely use. `arm()` prepares the recognizer with it
    /// so the first tap does not pay for loading it; a different vocabulary at `begin` just takes the slow path.
    public var armVocabulary: [String] = []
    /// Fires on every status change (interruption, recovery, loss). Main actor.
    public var onStatusChange: (@MainActor (ArmStatus) -> Void)?
    /// Active input, for example "AirPods Pro", when known.
    public var inputRouteName: String? { capture.inputRouteName }
    /// Set when the last finished utterance was cut short by an interruption. The returned
    /// transcript is then only what was recognized before the interruption.
    public private(set) var lastUtteranceInterruption: String?

    // MARK: Dependencies (injectable for tests)

    private let capture: AudioCapture
    private let permissions: SpeechPermissions
    private let backendFactory: BackendFactory
    private let analyzerPossible: @Sendable () -> Bool
    private let retryDelays: [Duration]
    private let armTimeout: Duration
    private let clock: any Clock<Duration>
    private let recognizerCheck: @Sendable (Locale) async -> String?
    private let warmer: SpeechWarmer
    private let router = BufferRouter()
    private let log = Logger(subsystem: "com.jargon.ios", category: "speech")

    private var armTask: Task<Void, Error>?
    private var recoveryTask: Task<Void, Never>?
    private var armGeneration = 0
    private var utterance: Utterance?
    /// Serializes capture teardown ahead of the next start.
    private var pendingStop: Task<Void, Never>?

    /// Longest `arm()` may take. Audio setup that has not finished by then is abandoned
    /// (and torn down when it eventually returns) instead of freezing the app.
    static let defaultArmTimeout: Duration = .seconds(8)

    public init() {
        #if os(iOS)
        let capture: AudioCapture = SessionAudioCapture()
        #else
        let capture: AudioCapture = UnavailableAudioCapture()
        #endif
        self.capture = capture
        self.permissions = LiveSpeechPermissions()
        self.backendFactory = LiveBackendFactory.make
        self.analyzerPossible = { SpeechTranscriber.isAvailable }
        self.retryDelays = [.zero, .milliseconds(500), .milliseconds(1500)]
        self.armTimeout = Self.defaultArmTimeout
        self.clock = ContinuousClock()
        self.recognizerCheck = { await SpeechCapabilities.noRecognizerReason(locale: $0) }
        self.warmer = .live
        capture.onEvent = { [weak self] event in self?.handle(event) }
    }

    init(
        capture: AudioCapture,
        permissions: SpeechPermissions,
        backendFactory: @escaping BackendFactory,
        analyzerPossible: @escaping @Sendable () -> Bool = { true },
        retryDelays: [Duration] = [.zero],
        armTimeout: Duration = LiveSpeechEngine.defaultArmTimeout,
        clock: any Clock<Duration> = ContinuousClock(),
        recognizerCheck: @escaping @Sendable (Locale) async -> String? = { _ in nil },
        warmer: SpeechWarmer = .none
    ) {
        self.capture = capture
        self.permissions = permissions
        self.backendFactory = backendFactory
        self.analyzerPossible = analyzerPossible
        self.retryDelays = retryDelays
        self.armTimeout = armTimeout
        self.clock = clock
        self.recognizerCheck = recognizerCheck
        self.warmer = warmer
        capture.onEvent = { [weak self] event in self?.handle(event) }
    }

    // MARK: Availability and assets

    public func availability(locale: Locale) async -> TranscriberAvailability {
        await SpeechCapabilities.availability(locale: locale)
    }

    public func installAssets(locale: Locale, progress: @escaping @Sendable (Double) -> Void) async throws {
        try await SpeechCapabilities.installAssets(locale: locale, progress: progress)
    }

    // MARK: Arm / disarm

    /// Idempotent. Call with the app in front: permission prompts and session activation
    /// from the background are refused by iOS. Also the way to recover from `.lost`.
    public func arm() async throws {
        if isArmed { return }
        if let armTask { return try await armTask.value }
        let task = Task { @MainActor in try await self.performArm() }
        armTask = task
        defer { armTask = nil }
        try await task.value
    }

    private func performArm() async throws {
        let generation = armGeneration
        recoveryTask?.cancel()
        if status != .disarmed { stopCapture() }  // restart from a clean session after interruption/loss
        status = .arming
        guard await permissions.requestMicrophone() else {
            status = .disarmed
            throw SpeechError.microphoneDenied
        }
        let speech = await permissions.requestSpeech()
        if speech == .denied, !analyzerPossible() {
            status = .disarmed
            throw SpeechError.speechDenied
        }
        // Do not light the microphone when nothing could turn it into text.
        if let reason = await recognizerCheck(armLocale) {
            status = .disarmed
            throw SpeechError.unavailable(reason)
        }
        guard generation == armGeneration else { throw CancellationError() }  // disarmed meanwhile
        await pendingStop?.value
        do {
            let capture = self.capture, router = self.router
            try await withDeadline(Self.seconds(armTimeout), clock: clock) { try await capture.start(router: router) }
        } catch {
            stopCapture()  // queued behind the setup, so a late success is torn down too
            let mapped: SpeechError = error is DeadlineExceeded ? .audioSession(Self.timeoutMessage) : Self.map(error)
            if generation == armGeneration { status = .lost(Self.reason(of: mapped)) }
            throw mapped
        }
        guard generation == armGeneration else { stopCapture(); throw CancellationError() }
        status = .armed
        // Not awaited: arm returns as soon as the mic is live, and the recognizer loads alongside it.
        warmNextUtterance(locale: armLocale, vocabulary: armVocabulary)
    }

    private var nextLocale: Locale?
    private var nextVocabulary: [String] = []

    /// Starts preparing the recognizer for the utterance after this one. Cheap when already warm.
    private func warmNextUtterance(locale: Locale, vocabulary: [String]) {
        nextLocale = locale; nextVocabulary = vocabulary
        warmer.warm(locale, vocabulary)
    }

    static let timeoutMessage: String = {
        #if targetEnvironment(simulator)
        return
            "The microphone did not respond in time. In the Simulator, macOS must allow microphone access for Simulator (System Settings > Privacy & Security > Microphone); answer any pending prompt, then try again."
        #else
        return "The microphone did not respond in time. Close other apps that use the microphone and try again."
        #endif
    }()

    private static func seconds(_ d: Duration) -> TimeInterval {
        let c = d.components
        return TimeInterval(c.seconds) + TimeInterval(c.attoseconds) / 1e18
    }

    /// Fire-and-forget teardown, ordered before any later start.
    private func stopCapture() {
        let previous = pendingStop
        let capture = self.capture
        pendingStop = Task { @MainActor in
            await previous?.value
            await capture.stop()
        }
    }

    public func disarm() {
        armGeneration += 1
        armTask?.cancel()
        armTask = nil
        recoveryTask?.cancel()
        recoveryTask = nil
        status = .disarmed  // before `cancel`: tearing down a live utterance must not prepare the next one
        cancel()
        warmer.discard()
        stopCapture()
    }

    // MARK: Utterances

    public func begin(
        locale: Locale, vocabulary: [String],
        onPartial: @escaping @Sendable (String) -> Void,
        onLevel: @escaping @Sendable (Float) -> Void
    ) async throws {
        switch status {
        case .armed: break
        case .disarmed, .arming: throw SpeechError.notArmed
        case .interrupted(let reason): throw SpeechError.audioSession(reason)
        case .recovering: throw SpeechError.audioSession("Restoring the microphone. Try again in a moment.")
        case .lost(let reason): throw SpeechError.audioSession(reason)
        }
        guard utterance == nil else { throw SpeechError.alreadyRecording }

        nextLocale = locale; nextVocabulary = vocabulary  // what the utterance after this one is warmed with
        let u = Utterance()
        utterance = u
        lastUtteranceInterruption = nil
        let gate = u.gate
        let pipe = u.pipe
        // Capture from this instant: audio spoken while the recognizer loads is kept.
        router.attach(
            .init(
                onBuffer: { pipe.push($0) },
                onLevel: { level in if gate.isOpen { onLevel(level) } }
            ))
        let factory = backendFactory
        u.startTask = Task { @MainActor [weak self] in
            let backend = try await factory(locale, vocabulary) { text in if gate.isOpen { onPartial(text) } }
            u.backend = backend
            guard self?.utterance === u else { backend.cancel(); throw SpeechError.notRecording }
            try await backend.start(audio: pipe.stream)
            guard self?.utterance === u else { backend.cancel(); throw SpeechError.notRecording }
        }
        do {
            try await u.startTask?.value
        } catch {
            if utterance === u { abort(u) }
            throw Self.map(error)
        }
    }

    public func finish() async throws -> Transcript {
        guard let u = utterance, !u.finishing else { throw SpeechError.notRecording }
        u.finishing = true
        do { try await u.startTask?.value } catch { throw Self.map(error) }  // begin already cleaned up
        guard utterance === u, let backend = u.backend else { throw SpeechError.notRecording }

        let seconds = router.detach()
        u.pipe.finish()
        let raw: String
        do {
            raw = try await backend.finish()
        } catch {
            teardown(u)
            if let note = u.interruption { throw SpeechError.audioSession(note) }
            throw Self.map(error)
        }
        guard utterance === u else { throw SpeechError.notRecording }  // cancelled while finalizing
        teardown(u)

        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty {
            if let note = u.interruption { throw SpeechError.audioSession(note) }
            throw SpeechError.nothingHeard
        }
        lastUtteranceInterruption = u.interruption
        return Transcript(text: text, engine: backend.engine, duration: seconds)
    }

    /// True once `finish()` has been called for the current utterance.
    var isFinishing: Bool { utterance?.finishing == true }

    public func cancel() {
        guard let u = utterance else { return }
        abort(u)
    }

    private func abort(_ u: Utterance) {
        router.detach()
        u.pipe.finish()
        u.backend?.cancel()
        teardown(u)
    }

    private func teardown(_ u: Utterance) {
        u.gate.close()
        guard utterance === u else { return }
        utterance = nil
        // The result is about to be rewritten and inserted; the next tap should find a prepared recognizer.
        if status == .armed, let nextLocale { warmNextUtterance(locale: nextLocale, vocabulary: nextVocabulary) }
    }

    // MARK: Interruptions, route changes, resets

    private func handle(_ event: CaptureEvent) {
        let action = ArmRecoveryPolicy.action(for: event, status: status)
        log.info("event \(String(describing: event), privacy: .public) -> \(String(describing: action), privacy: .public)")
        switch action {
        case .none:
            break
        case .markInterrupted(let reason):
            recoveryTask?.cancel()
            utterance?.noteInterruption(reason)
            status = .interrupted(reason)
        case .restart:
            startRecovery(rebuild: false)
        case .rebuild:
            utterance?.noteInterruption("Audio services were reset.")
            startRecovery(rebuild: true)
        case .lose(let reason):
            lose(reason)
        }
    }

    private func startRecovery(rebuild: Bool) {
        recoveryTask?.cancel()
        status = .recovering
        let generation = armGeneration
        recoveryTask = Task { @MainActor [weak self] in
            var lastReason = "The microphone could not be restored."
            for delay in self?.retryDelays ?? [] {
                if delay > .zero { try? await Task.sleep(for: delay) }
                guard !Task.isCancelled, let self, self.armGeneration == generation else { return }
                do {
                    if rebuild { try await self.capture.rebuild() } else { try await self.capture.restart() }
                    guard !Task.isCancelled, self.armGeneration == generation else { return }
                    self.status = .armed
                    return
                } catch {
                    lastReason = Self.reason(of: Self.map(error))
                }
            }
            guard !Task.isCancelled, let self, self.armGeneration == generation else { return }
            self.lose(lastReason)
        }
    }

    private func lose(_ reason: String) {
        recoveryTask?.cancel()
        utterance?.noteInterruption(reason)
        warmer.discard()
        stopCapture()
        status = .lost(reason)
    }

    // MARK: Helpers

    private static func map(_ error: Error) -> SpeechError {
        if let e = error as? SpeechError { return e }
        if error is CancellationError { return .notRecording }
        return .recognition(error.localizedDescription)
    }

    private static func reason(of error: SpeechError) -> String {
        switch error {
        case .audioSession(let m), .unavailable(let m), .recognition(let m): return m
        case .microphoneDenied: return "Microphone access is turned off for Jargon."
        case .speechDenied: return "Speech recognition is turned off for Jargon."
        default: return "The microphone could not be started."
        }
    }
}

/// How the engine prepares a recognizer ahead of `begin`. Injected so tests can watch it.
struct SpeechWarmer: Sendable {
    /// Must return immediately; the work happens on its own task.
    var warm: @Sendable (Locale, [String]) -> Void
    var discard: @Sendable () -> Void

    static let live = SpeechWarmer(
        warm: { AnalyzerWarmup.warm(locale: $0, vocabulary: $1) },
        discard: { AnalyzerWarmup.discard() })
    static let none = SpeechWarmer(warm: { _, _ in }, discard: {})
}

/// State for one `begin`...`finish` span.
@MainActor
private final class Utterance {
    let pipe = AudioPipe()
    let gate = CallbackGate()
    var backend: (any RecognitionBackend)?
    var startTask: Task<Void, Error>?
    var finishing = false
    private(set) var interruption: String?

    func noteInterruption(_ reason: String) { if interruption == nil { interruption = reason } }
}

/// Stops late partial/level callbacks once an utterance is over.
final class CallbackGate: Sendable {
    private let open = OSAllocatedUnfairLock(initialState: true)
    var isOpen: Bool { open.withLock { $0 } }
    func close() { open.withLock { $0 = false } }
}
