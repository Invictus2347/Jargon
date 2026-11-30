import AVFoundation
import Foundation
import JargonCore
import JargonTestSupport
import Speech
import Testing
@testable import JargonSpeech

// MARK: Fakes

@MainActor
final class FakeCapture: AudioCapture {
    var onEvent: (@MainActor (CaptureEvent) -> Void)?
    var inputRouteName: String? = "Fake Mic"
    var router: BufferRouter?
    var startError: Error?
    var restartFailuresRemaining = 0
    private(set) var starts = 0, restarts = 0, rebuilds = 0, stops = 0

    /// When set, `start` suspends until the gate opens.
    var startGate: Gate?
    func start(router: BufferRouter) async throws {
        starts += 1
        if let startGate { await startGate.wait() }
        if let startError { throw startError }
        self.router = router
    }
    func restart() async throws {
        restarts += 1
        if restartFailuresRemaining > 0 { restartFailuresRemaining -= 1; throw SpeechError.audioSession("still busy") }
    }
    func rebuild() async throws { rebuilds += 1 }
    func stop() async { stops += 1 }

    /// Simulates the hardware tap.
    func deliver(_ buffer: AVAudioPCMBuffer) { router?.handle(buffer) }
    func fire(_ event: CaptureEvent) { onEvent?(event) }
}

struct FakePermissions: SpeechPermissions {
    var mic = true
    var speech: SpeechPermission = .authorized
    func requestMicrophone() async -> Bool { mic }
    func requestSpeech() async -> SpeechPermission { speech }
}

final class FakeBackend: RecognitionBackend, @unchecked Sendable {
    let engine: TranscriberEngine = .speechAnalyzer
    private let lock = NSLock()
    private var _buffers = 0
    private var _cancelled = false
    private var pump: Task<Void, Never>?
    var result: Result<String, SpeechError>
    /// When set, `start` suspends until the gate opens.
    var startGate: Gate?
    private var _startEntered = false
    let onPartial: @Sendable (String) -> Void

    init(result: Result<String, SpeechError>, onPartial: @escaping @Sendable (String) -> Void) {
        self.result = result; self.onPartial = onPartial
    }
    private func bump() -> Int { lock.lock(); defer { lock.unlock() }; _buffers += 1; return _buffers }
    var buffers: Int { lock.lock(); defer { lock.unlock() }; return _buffers }
    var cancelled: Bool { lock.lock(); defer { lock.unlock() }; return _cancelled }
    var startEntered: Bool { lock.lock(); defer { lock.unlock() }; return _startEntered }

    func start(audio: AsyncStream<SendableBuffer>) async throws {
        lock.withLock { _startEntered = true }
        if let startGate { await startGate.wait() }
        pump = Task { [self] in
            for await _ in audio { let n = bump(); onPartial("partial \(n)") }
        }
    }
    func finish() async throws -> String {
        await pump?.value
        return try result.get()
    }
    func cancel() { lock.lock(); _cancelled = true; lock.unlock(); pump?.cancel() }
}

@MainActor
final class Harness {
    let capture = FakeCapture()
    var permissions = FakePermissions()
    var backendResult: Result<String, SpeechError> = .success("hello world")
    var backendStartGate: Gate?
    var factoryError: SpeechError?
    private(set) var backends: [FakeBackend] = []
    var analyzerPossible = true
    var retryDelays: [Duration] = [.zero]

    func makeEngine() -> LiveSpeechEngine {
        let result = backendResult, gate = backendStartGate, error = factoryError
        let box = BackendBox()
        let engine = LiveSpeechEngine(
            capture: capture, permissions: permissions,
            backendFactory: { _, _, onPartial in
                if let error { throw error }
                let b = FakeBackend(result: result, onPartial: onPartial)
                b.startGate = gate
                box.add(b)
                return b
            },
            analyzerPossible: { [analyzerPossible] in analyzerPossible },
            retryDelays: retryDelays)
        self.box = box
        return engine
    }
    private var box: BackendBox?
    var lastBackend: FakeBackend? { box?.last }
}
final class BackendBox: @unchecked Sendable {
    private let lock = NSLock(); private var all: [FakeBackend] = []
    func add(_ b: FakeBackend) { lock.lock(); all.append(b); lock.unlock() }
    var last: FakeBackend? { lock.lock(); defer { lock.unlock() }; return all.last }
}

private func begin(_ engine: LiveSpeechEngine, partials: PartialLog = PartialLog(), levels: Counter = Counter()) async throws {
    try await engine.begin(
        locale: Locale(identifier: "en_US"), vocabulary: ["Jargon"],
        onPartial: { partials.add($0) }, onLevel: { _ in levels.add() })
}
final class PartialLog: @unchecked Sendable {
    private let lock = NSLock(); private var items: [String] = []
    func add(_ s: String) { lock.lock(); items.append(s); lock.unlock() }
    var all: [String] { lock.lock(); defer { lock.unlock() }; return items }
}

// MARK: Lifecycle

@MainActor
@Suite struct EngineLifecycleTests {
    @Test func armStartsCaptureAndIsIdempotent() async throws {
        let h = Harness(); let engine = h.makeEngine()
        #expect(engine.isArmed == false)
        try await engine.arm()
        try await engine.arm()
        #expect(engine.isArmed && engine.status == .armed)
        #expect(h.capture.starts == 1)
        engine.disarm()
        #expect(engine.status == .disarmed)
        #expect(await waitUntil { h.capture.stops >= 1 })
    }

    @Test func permissionDenialsAreReportedNotFaked() async {
        let h = Harness(); h.permissions.mic = false
        let engine = h.makeEngine()
        await #expect(throws: SpeechError.microphoneDenied) { try await engine.arm() }
        #expect(engine.status == .disarmed)

        let h2 = Harness(); h2.permissions.speech = .denied; h2.analyzerPossible = false
        let e2 = h2.makeEngine()
        await #expect(throws: SpeechError.speechDenied) { try await e2.arm() }

        // Speech permission is not needed when SpeechTranscriber is usable.
        let h3 = Harness(); h3.permissions.speech = .denied; h3.analyzerPossible = true
        let e3 = h3.makeEngine()
        try? await e3.arm()
        #expect(e3.isArmed)
    }

    @Test func sessionFailureLeavesLostStatusWithReason() async {
        let h = Harness(); h.capture.startError = SpeechError.audioSession("Another app or call is using the microphone.")
        let engine = h.makeEngine()
        await #expect(throws: SpeechError.audioSession("Another app or call is using the microphone.")) { try await engine.arm() }
        #expect(engine.status == .lost("Another app or call is using the microphone."))
        #expect(!engine.isArmed)
    }

    @Test func beginAndFinishRequireArmAndBeginFirst() async throws {
        let h = Harness(); let engine = h.makeEngine()
        await #expect(throws: SpeechError.notArmed) { try await begin(engine) }
        try await engine.arm()
        await #expect(throws: SpeechError.notRecording) { _ = try await engine.finish() }
    }

    @Test func fullUtteranceReturnsBackendTextWithDuration() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        let partials = PartialLog(), levels = Counter()
        try await begin(engine, partials: partials, levels: levels)
        for _ in 0..<5 { h.capture.deliver(makeFloatBuffer(rate: 48_000, frames: 4_800)) }  // 0.5 s
        #expect(await waitUntil { h.lastBackend?.buffers == 5 })
        #expect(!partials.all.isEmpty)
        #expect(levels.value >= 1)
        let t = try await engine.finish()
        #expect(t.text == "hello world" && t.engine == .speechAnalyzer)
        #expect(abs(t.duration - 0.5) < 0.01)
        #expect(engine.isArmed)  // still armed for the next utterance
        // Buffers after finish are discarded again: the tap has no sink.
        #expect(h.capture.router?.isAttached == false)
        h.capture.deliver(makeFloatBuffer())
        #expect(h.lastBackend?.buffers == 5)
    }

    @Test func emptyTranscriptIsNothingHeardNotAnInvention() async throws {
        let h = Harness(); h.backendResult = .success("   ")
        let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        h.capture.deliver(makeFloatBuffer(amplitude: 0))
        await #expect(throws: SpeechError.nothingHeard) { _ = try await engine.finish() }
        #expect(engine.isArmed)
        // A new utterance works afterwards.
        try await begin(engine)
        _ = try? await engine.finish()
    }

    @Test func recognitionFailureSurfacesAsError() async throws {
        let h = Harness(); h.backendResult = .failure(.recognition("model crashed"))
        let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        await #expect(throws: SpeechError.recognition("model crashed")) { _ = try await engine.finish() }
    }

    @Test func secondBeginIsRejected() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        await #expect(throws: SpeechError.alreadyRecording) { try await begin(engine) }
        engine.cancel()
    }

    @Test func backendUnavailableCleansUp() async throws {
        let h = Harness(); h.factoryError = .unavailable("No speech here")
        let engine = h.makeEngine()
        try await engine.arm()
        await #expect(throws: SpeechError.unavailable("No speech here")) { try await begin(engine) }
        #expect(h.capture.router?.isAttached == false)
        await #expect(throws: SpeechError.notRecording) { _ = try await engine.finish() }
    }

    @Test func cancelDiscardsAudioAndStopsCallbacks() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        let partials = PartialLog()
        try await begin(engine, partials: partials)
        h.capture.deliver(makeFloatBuffer())
        #expect(await waitUntil { h.lastBackend?.buffers == 1 })
        engine.cancel()
        #expect(h.lastBackend?.cancelled == true)
        #expect(h.capture.router?.isAttached == false)
        let count = partials.all.count
        h.capture.deliver(makeFloatBuffer())  // no sink is attached any more, so the buffer is dropped on the spot
        #expect(partials.all.count == count)
        await #expect(throws: SpeechError.notRecording) { _ = try await engine.finish() }
        #expect(engine.isArmed)
    }

    @Test func cancelWhileRecognizerIsStartingAbortsBegin() async throws {
        let gate = Gate()
        let h = Harness(); h.backendStartGate = gate
        let engine = h.makeEngine()
        try await engine.arm()
        let task = Task { @MainActor in try await begin(engine) }
        #expect(await waitUntil { h.lastBackend?.startEntered == true })
        engine.cancel()
        gate.open()
        await #expect(throws: SpeechError.notRecording) { try await task.value }
        #expect(h.lastBackend?.cancelled == true)
    }

    @Test func finishDuringStartWaitsForRecognizer() async throws {
        let gate = Gate()
        let h = Harness(); h.backendStartGate = gate
        let engine = h.makeEngine()
        try await engine.arm()
        let starting = Task { @MainActor in try await begin(engine) }
        #expect(await waitUntil { h.lastBackend?.startEntered == true })
        h.capture.deliver(makeFloatBuffer())  // pre-roll before the recognizer is ready
        let finishing = Task { @MainActor in try await engine.finish() }  // stop tapped before start completed
        #expect(await waitUntil { engine.isFinishing })
        gate.open()
        let t = try await finishing.value
        try await starting.value
        #expect(t.text == "hello world")
        #expect(h.lastBackend?.buffers == 1)  // pre-roll was not lost
    }
}

// MARK: Interruptions and route changes

@MainActor
@Suite struct EngineRecoveryTests {
    @Test func interruptionMarksStatusAndBlocksBeginUntilRestarted() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        h.capture.fire(.interruptionBegan("Audio was interrupted (a call, Siri or another app)."))
        #expect(engine.status == .interrupted("Audio was interrupted (a call, Siri or another app)."))
        #expect(!engine.isArmed)
        await #expect(throws: SpeechError.audioSession("Audio was interrupted (a call, Siri or another app).")) { try await begin(engine) }

        h.capture.fire(.interruptionEnded(shouldResume: true))
        #expect(await waitUntil { engine.isArmed })
        #expect(h.capture.restarts == 1)
        try await begin(engine)
        engine.cancel()
    }

    @Test func interruptionMidUtteranceKeepsRecognizedTextAndIsReported() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        h.capture.deliver(makeFloatBuffer())
        h.capture.fire(.interruptionBegan("Phone call"))
        let t = try await engine.finish()
        #expect(t.text == "hello world")
        #expect(engine.lastUtteranceInterruption == "Phone call")
    }

    @Test func interruptionMidUtteranceWithNothingRecognizedIsAnErrorNotSilence() async throws {
        let h = Harness(); h.backendResult = .success("")
        let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        h.capture.fire(.interruptionBegan("Phone call"))
        await #expect(throws: SpeechError.audioSession("Phone call")) { _ = try await engine.finish() }
    }

    @Test func configurationChangeRestartsEngineAndUtteranceContinues() async throws {
        // AirPods connect mid-utterance: engine config change, restart, audio resumes.
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        h.capture.deliver(makeFloatBuffer(rate: 48_000))
        h.capture.fire(.routeChanged(.deviceAdded))
        h.capture.fire(.configurationChanged)
        #expect(await waitUntil { engine.isArmed })
        #expect(h.capture.restarts == 1)
        h.capture.deliver(makeFloatBuffer(rate: 16_000, frames: 1_600))
        #expect(await waitUntil { h.lastBackend?.buffers == 2 })
        let t = try await engine.finish()
        #expect(t.text == "hello world")
        #expect(engine.lastUtteranceInterruption == nil)
    }

    @Test func failedRestartRetriesThenSucceeds() async throws {
        let h = Harness(); h.capture.restartFailuresRemaining = 2; h.retryDelays = [.zero, .zero, .zero]
        let engine = h.makeEngine()
        try await engine.arm()
        h.capture.fire(.configurationChanged)
        #expect(engine.status == .recovering)
        #expect(await waitUntil { engine.isArmed })
        #expect(h.capture.restarts == 3)
    }

    @Test func exhaustedRetriesLoseTheSessionHonestly() async throws {
        let h = Harness(); h.capture.restartFailuresRemaining = 99; h.retryDelays = [.zero, .zero]
        let engine = h.makeEngine()
        let seen = StatusLog(); engine.onStatusChange = { seen.add($0) }
        try await engine.arm()
        h.capture.fire(.interruptionBegan("Call"))
        h.capture.fire(.interruptionEnded(shouldResume: true))
        #expect(await waitUntil { engine.status == .lost("still busy") })
        #expect(!engine.isArmed)
        #expect(seen.all.contains(.recovering) && seen.all.last == .lost("still busy"))
        await #expect(throws: SpeechError.audioSession("still busy")) { try await begin(engine) }
        // Foregrounding and re-arming recovers.
        h.capture.restartFailuresRemaining = 0
        try await engine.arm()
        #expect(engine.isArmed && h.capture.starts == 2)
    }

    @Test func mediaServicesResetRebuildsEverything() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        h.capture.fire(.mediaServicesLost)
        #expect(engine.status == .interrupted("Audio services restarted."))
        h.capture.fire(.mediaServicesReset)
        #expect(await waitUntil { engine.isArmed })
        #expect(h.capture.rebuilds == 1)
    }

    @Test func noSuitableRouteLosesSession() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        h.capture.fire(.routeChanged(.noSuitableRoute))
        #expect(engine.status == .lost("No microphone is available."))
    }

    @Test func disarmCancelsEverythingAndIgnoresLateEvents() async throws {
        let h = Harness(); let engine = h.makeEngine()
        try await engine.arm()
        try await begin(engine)
        engine.disarm()
        #expect(engine.status == .disarmed)
        h.capture.fire(.configurationChanged)  // a disarmed engine ignores the event synchronously
        #expect(h.capture.restarts == 0 && engine.status == .disarmed)
        await #expect(throws: SpeechError.notRecording) { _ = try await engine.finish() }
    }
}

final class StatusLog: @unchecked Sendable {
    private let lock = NSLock(); private var items: [ArmStatus] = []
    func add(_ s: ArmStatus) { lock.lock(); items.append(s); lock.unlock() }
    var all: [ArmStatus] { lock.lock(); defer { lock.unlock() }; return items }
}

// MARK: Policy table

@Suite struct RecoveryPolicyTests {
    @Test func table() {
        typealias P = ArmRecoveryPolicy
        #expect(P.action(for: .interruptionBegan("x"), status: .armed) == .markInterrupted("x"))
        #expect(P.action(for: .interruptionEnded(shouldResume: false), status: .interrupted("x")) == .restart)
        #expect(P.action(for: .configurationChanged, status: .armed) == .restart)
        #expect(P.action(for: .configurationChanged, status: .interrupted("x")) == .none)
        #expect(P.action(for: .routeChanged(.deviceAdded), status: .armed) == .none)
        #expect(P.action(for: .routeChanged(.deviceRemoved), status: .armed) == .none)
        #expect(P.action(for: .routeChanged(.categoryChanged), status: .armed) == .restart)
        #expect(P.action(for: .routeChanged(.noSuitableRoute), status: .armed) == .lose("No microphone is available."))
        #expect(P.action(for: .mediaServicesReset, status: .armed) == .rebuild)
        for status: ArmStatus in [.disarmed, .arming, .lost("x")] {
            #expect(P.action(for: .interruptionEnded(shouldResume: true), status: status) == .none)
            #expect(P.action(for: .mediaServicesReset, status: status) == .none)
        }
    }
}

// MARK: Backend choice, arm guards

@Suite struct BackendChoiceTests {
    typealias C = BackendChoice
    @Test func installedUsesAnalyzer() {
        #expect(C.decide(analyzerStatus: .installed, sf: .ready, speechAuthorized: true, localeName: "English") == .analyzer)
        // Speech authorization is not needed for the analyzer.
        #expect(C.decide(analyzerStatus: .installed, sf: .unavailable("x"), speechAuthorized: false, localeName: "English") == .analyzer)
    }
    @Test func missingAssetsFallBackToSFAndInstall() {
        for st in [AssetInventory.Status.supported, .downloading] {
            #expect(C.decide(analyzerStatus: st, sf: .ready, speechAuthorized: true, localeName: "English") == .sfWhileInstalling)
        }
    }
    @Test func missingAssetsWithoutSFFailsWithoutBlamingTheDevice() {
        let c = C.decide(analyzerStatus: .supported, sf: .unavailable("Allow speech recognition first."), speechAuthorized: false, localeName: "English")
        #expect(c == .fail(.unavailable("Speech for English is downloading. Try again in a moment.")))
    }
    @Test func unsupportedAnalyzerUsesSFOrFails() {
        #expect(C.decide(analyzerStatus: nil, sf: .ready, speechAuthorized: true, localeName: "English") == .sf)
        #expect(C.decide(analyzerStatus: .unsupported, sf: .ready, speechAuthorized: false, localeName: "English") == .fail(.speechDenied))
        #expect(C.decide(analyzerStatus: nil, sf: .unavailable("nope"), speechAuthorized: true, localeName: "English") == .fail(.unavailable("nope")))
    }
}

@MainActor
@Suite struct ArmGuardTests {
    @Test func armRefusesWhenNoRecognizerCanRunAndNeverStartsTheMic() async {
        let capture = FakeCapture()
        let engine = LiveSpeechEngine(
            capture: capture, permissions: FakePermissions(),
            backendFactory: { _, _, _ in throw SpeechError.unavailable("unused") },
            recognizerCheck: { _ in "On-device recognition for English is not available on this device." })
        await #expect(throws: SpeechError.unavailable("On-device recognition for English is not available on this device.")) { try await engine.arm() }
        #expect(capture.starts == 0 && engine.status == .disarmed)
    }

    @Test func armTimesOutInsteadOfBlockingAndLeavesCleanState() async throws {
        let gate = Gate(), clock = ManualClock()
        let capture = FakeCapture(); capture.startGate = gate
        let engine = LiveSpeechEngine(
            capture: capture, permissions: FakePermissions(),
            backendFactory: { _, _, _ in throw SpeechError.unavailable("unused") },
            armTimeout: .seconds(8), clock: clock)
        let arming = Task { @MainActor in try await engine.arm() }
        #expect(await waitUntil { clock.sleeperCount == 1 })
        clock.advance(by: .seconds(8))
        var thrown: SpeechError?
        do { try await arming.value } catch { thrown = error as? SpeechError }
        guard case .audioSession(let msg)? = thrown else { Issue.record("expected audioSession, got \(String(describing: thrown))"); return }
        #expect(msg.contains("microphone"))
        #expect(!engine.isArmed)
        if case .lost = engine.status {} else { Issue.record("status \(engine.status)") }
        // The abandoned setup is torn down once it returns.
        gate.open()
        #expect(await waitUntil { capture.stops >= 1 })
    }
}
