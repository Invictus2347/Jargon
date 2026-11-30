#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
import JargonSpeech
import JargonRewrite
import JargonTestSupport
@testable import Jargon

// MARK: Fakes (in-process, deterministic)

@MainActor
final class FakeSpeech: SpeechEngine {
    var isArmed = false
    var armError: SpeechError?
    /// When true, `arm` never finishes on its own; it ends only when cancelled.
    var armHangs = false
    var beginError: SpeechError?
    var transcript = "hello world"
    var finishError: SpeechError?
    /// When true, `finish` never answers; it ends only when cancelled.
    var finishHangs = false
    private(set) var armCalls = 0, disarmCalls = 0, cancelCalls = 0, beginCalls = 0
    private(set) var lastVocabulary: [String] = []
    var onPartial: (@Sendable (String) -> Void)?
    var onLevel: (@Sendable (Float) -> Void)?
    private var recording = false

    func availability(locale: Locale) async -> TranscriberAvailability { .ready(.sfSpeechOnDevice) }
    func installAssets(locale: Locale, progress: @escaping @Sendable (Double) -> Void) async throws {}
    func arm() async throws {
        armCalls += 1
        if armHangs { try await suspendUntilCancelled() }
        if let armError { throw armError }
        isArmed = true
    }
    func disarm() { disarmCalls += 1; isArmed = false; recording = false }
    func begin(
        locale: Locale, vocabulary: [String],
        onPartial: @escaping @Sendable (String) -> Void,
        onLevel: @escaping @Sendable (Float) -> Void
    ) async throws {
        beginCalls += 1
        guard isArmed else { throw SpeechError.notArmed }
        if let beginError { throw beginError }
        lastVocabulary = vocabulary
        self.onPartial = onPartial; self.onLevel = onLevel
        recording = true
    }
    func finish() async throws -> Transcript {
        guard recording else { throw SpeechError.notRecording }
        if finishHangs { try await suspendUntilCancelled() }
        recording = false
        if let finishError { throw finishError }
        return Transcript(text: transcript, engine: .sfSpeechOnDevice, duration: 1)
    }
    func cancel() { cancelCalls += 1; recording = false }
}

final class FakeComposer: Composer, @unchecked Sendable {
    private let lock = NSLock()
    private var _requests: [ComposeRequest] = []
    var result: Result<String, ComposeError> = .success("REWRITTEN")
    /// When true, `compose` never answers; it ends only when cancelled.
    var hangs = false
    /// When set, `compose` waits here and then answers, whether or not it was cancelled meanwhile.
    var gate: Gate?
    private var _returned = 0
    /// How many `compose` calls have produced an answer.
    var returned: Int { lock.withLock { _returned } }
    var requests: [ComposeRequest] { lock.lock(); defer { lock.unlock() }; return _requests }
    private func record(_ r: ComposeRequest) { lock.withLock { _requests.append(r) } }
    func status(of provider: ProviderID) async -> ProviderStatus {
        ProviderStatus(id: provider, available: true, unavailableReason: nil, hasKey: true, consented: true)
    }
    func compose(_ request: ComposeRequest, using provider: ProviderID) async throws -> ComposeResult {
        record(request)
        if hangs { try await suspendUntilCancelled() }
        if let gate { await gate.wait() }
        lock.withLock { _returned += 1 }
        return ComposeResult(text: try result.get(), provider: provider)
    }
}

/// Records what the session asked of a provider and whether compose found it warm. Prewarm finishing is
/// signalled, so tests wait for it instead of sleeping.
final class SlowStartComposer: Composer, ComposerPrewarming, @unchecked Sendable {
    private let lock = NSLock()
    private var warm = false
    private var _prewarms: [(JargonMode, ProviderID)] = []
    private var _composeFoundWarm: [Bool] = []
    private var waiters: [(Int, CheckedContinuation<Void, Never>)] = []
    var prewarms: [JargonMode] { lock.withLock { _prewarms.map(\.0) } }
    var prewarmProviders: [ProviderID] { lock.withLock { _prewarms.map(\.1) } }
    var composeFoundWarm: [Bool] { lock.withLock { _composeFoundWarm } }
    func status(of provider: ProviderID) async -> ProviderStatus {
        ProviderStatus(id: provider, available: true, unavailableReason: nil, hasKey: true, consented: true)
    }
    func prewarm(mode: JargonMode, role: RolePreset?, provider: ProviderID) async {
        let ready: [CheckedContinuation<Void, Never>] = lock.withLock {
            _prewarms.append((mode, provider)); warm = true
            let go = waiters.filter { $0.0 <= _prewarms.count }
            waiters.removeAll { $0.0 <= _prewarms.count }
            return go.map(\.1)
        }
        ready.forEach { $0.resume() }
    }
    /// Returns once `n` prewarms have completed.
    func waitForPrewarms(_ n: Int) async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let done = lock.withLock { () -> Bool in
                if _prewarms.count >= n { return true }
                waiters.append((n, c)); return false
            }
            if done { c.resume() }
        }
    }
    func compose(_ request: ComposeRequest, using provider: ProviderID) async throws -> ComposeResult {
        lock.withLock {
            _composeFoundWarm.append(warm); warm = false
        }
        return ComposeResult(text: "REWRITTEN", provider: provider)
    }
}

final class MemorySettings: SettingsStore, @unchecked Sendable {
    var value = JargonSettings()
    func load() -> JargonSettings { value }
    func save(_ settings: JargonSettings) { value = settings }
}
final class MemoryMappings: MappingStore, @unchecked Sendable {
    struct Locked: Error {}
    var items: [Mapping] = []
    var failing = false
    func list() throws -> [Mapping] { if failing { throw Locked() }; return items }
    func upsert(_ mapping: Mapping) throws { items.removeAll { $0.id == mapping.id }; items.append(mapping) }
    func delete(id: UUID) throws { items.removeAll { $0.id == id } }
}
final class MemoryRoles: RoleStore, @unchecked Sendable {
    func builtIns() -> [RolePreset] { [RolePreset(id: "auto", name: "Auto", systemPrompt: "p", isBuiltIn: true)] }
    func custom() throws -> [RolePreset] { [] }
    func saveCustom(_ roles: [RolePreset]) throws {}
    func role(id: String) -> RolePreset? { builtIns().first { $0.id == id } }
}
final class MemoryHistory: HistoryStore, @unchecked Sendable {
    var entries: [HistoryEntry] = []
    func list() throws -> [HistoryEntry] { entries }
    func append(_ entry: HistoryEntry) throws { entries.append(entry) }
    func delete(id: UUID) throws { entries.removeAll { $0.id == id } }
    func clear() throws { entries = [] }
}
/// Replaces "jargon" with "Jargon" so a test can see that mappings ran before composing.
struct FakeMappingEngine: MappingEngine {
    func apply(to text: String, mappings: [Mapping]) -> MappingOutcome {
        MappingOutcome(text: mappings.isEmpty ? text : text.replacingOccurrences(of: "jargon", with: "Jargon"), applied: [])
    }
    func vocabulary(from mappings: [Mapping], limit: Int) -> [String] { mappings.map(\.canonical) }
}

final class TestClock: @unchecked Sendable {
    var now = Date(timeIntervalSince1970: 1_700_000_000)
    func advance(_ s: TimeInterval) { now = now.addingTimeInterval(s) }
}

// MARK: Tests

@MainActor
final class DictationSessionTests: XCTestCase {
    private var dir: URL!
    private var clock: TestClock!
    private var speech: FakeSpeech!
    private var composer: FakeComposer!
    private var settings: MemorySettings!
    private var mappings: MemoryMappings!
    private var history: MemoryHistory!
    private var channel: FlowChannel!
    private var session: DictationSession!

    override func setUp() async throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("session-\(UUID().uuidString)")
        clock = TestClock(); speech = FakeSpeech(); composer = FakeComposer()
        settings = MemorySettings(); mappings = MemoryMappings(); history = MemoryHistory()
        channel = try FlowChannel(directory: dir)
        session = makeSession()
    }

    private func makeSession(composer custom: (any Composer)? = nil) -> DictationSession {
        let ch = channel
        let clock = clock!
        return DictationSession(
            settingsStore: settings, mappingStore: mappings, roleStore: MemoryRoles(), historyStore: history,
            keychain: KeychainStore(service: "com.jargon.ios.tests"), composer: custom ?? composer, speech: speech,
            channel: ch, mappingEngine: FakeMappingEngine(), clock: { clock.now }, tickerEnabled: false,
            defaults: UserDefaults(suiteName: "session-tests-\(dir.lastPathComponent)"))
    }

    private func send(
        _ kind: FlowCommandKind, mode: JargonMode? = nil, context: CursorContext? = nil,
        resultID: UUID? = nil, age: TimeInterval = 0
    ) throws -> FlowCommand {
        let c = FlowCommand(kind: kind, mode: mode, context: context, resultID: resultID, issuedAt: clock.now.addingTimeInterval(-age))
        try channel.send(c)
        session.pollCommand()
        return c
    }

    /// Waits for the arm, begin and rewrite work the session has already scheduled.
    private func settle() async { await session.settled() }

    /// Waits until the session reaches `phase`; fails after a generous bound instead of hanging.
    private func waitForPhase(_ phase: FlowPhase, in s: DictationSession) async {
        let reached = await waitUntil { s.state.phase == phase }
        XCTAssertTrue(reached, "never reached \(phase), stuck in \(s.state.phase)")
    }

    private func published() throws -> FlowState { try XCTUnwrap(channel.readState()) }

    // MARK: Cycle

    func testLaunchPublishesIdleAndKeepsCounters() throws {
        var old = FlowState(); old.phase = .armed; old.generation = 9; old.revision = 40
        try channel.writeState(old)
        let again = makeSession()
        let s = try published()
        XCTAssertEqual(s.phase, .idle, "a stale armed file from a dead process must not survive")
        XCTAssertEqual(s.generation, 9)
        XCTAssertGreaterThan(s.revision, 40)
        XCTAssertEqual(again.state, s)
    }

    func testFullKeyboardCycleStartStopReadyConsumed() async throws {
        mappings.items = [Mapping(canonical: "Jargon", aliases: [MappingAlias(text: "jargon")])]
        speech.transcript = "open jargon now"
        await session.arm()
        XCTAssertEqual(session.state.phase, .armed)
        XCTAssertTrue(speech.isArmed)
        XCTAssertNotNil(try published().armedUntil)

        let start = try send(.start, mode: .plain)
        await settle()
        var s = try published()
        XCTAssertEqual(s.phase, .recording)
        XCTAssertEqual(s.generation, 1)
        XCTAssertEqual(s.lastCommandID, start.id)
        XCTAssertEqual(speech.lastVocabulary, ["Jargon"])

        speech.onPartial?("open jar")
        speech.onLevel?(0.4)
        let sawPartial = await waitUntil { (try? self.published().partialText) == "open jar" }
        XCTAssertTrue(sawPartial, "the partial was never published")

        _ = try send(.stop)
        await session.stop()
        s = try published()
        XCTAssertEqual(s.phase, .ready)
        let result = try XCTUnwrap(s.result)
        XCTAssertEqual(result.text, "open Jargon now", "mappings run before the result is published")
        XCTAssertEqual(result.generation, s.generation)
        XCTAssertEqual(s.lastCommandID, start.id)
        XCTAssertEqual(session.lastResult, result)
        XCTAssertTrue(composer.requests.isEmpty, "Plain never calls a provider")

        _ = try send(.consumed, resultID: result.id)
        s = try published()
        XCTAssertEqual(s.phase, .armed)
        XCTAssertNil(s.result)
        XCTAssertEqual(session.lastResult, result, "Copy still works after the keyboard inserted")
    }

    func testRevisionIsStrictlyIncreasingAcrossTheWholeCycle() async throws {
        var revisions: [UInt64] = [try published().revision]
        func note() throws { let r = try published().revision; XCTAssertGreaterThan(r, revisions.last!); revisions.append(r) }
        await session.arm(); try note()
        _ = try send(.start, mode: .plain); try note()
        await settle(); try note()
        _ = try send(.stop); await session.stop(); try note()
        session.tick(); clock.advance(2); session.tick(); try note()
    }

    func testDuplicateCommandFileDoesNotStartTwice() async throws {
        await session.arm()
        let c = FlowCommand(kind: .start, mode: .plain, issuedAt: clock.now)
        try channel.send(c)
        session.pollCommand(); session.pollCommand(); session.pollCommand()
        await settle()
        XCTAssertEqual(try published().generation, 1)
        XCTAssertEqual(speech.beginCalls, 1)
    }

    func testCommandLeftOnDiskBeforeLaunchIsNotReplayed() async throws {
        let c = FlowCommand(kind: .start, mode: .plain, issuedAt: clock.now)
        try channel.send(c)
        let relaunched = makeSession()
        await relaunched.arm()
        relaunched.pollCommand()
        await settle()
        XCTAssertEqual(try published().generation, 0)
        XCTAssertEqual(speech.beginCalls, 0)
    }

    func testStaleStartCommandIsIgnored() async throws {
        await session.arm()
        _ = try send(.start, mode: .plain, age: 120)
        await settle()
        XCTAssertEqual(try published().generation, 0)
        XCTAssertEqual(try published().phase, .armed)
    }

    func testStartWhenNotArmedWritesFaultAndDoesNotClaimTheGeneration() async throws {
        _ = try send(.start, mode: .plain)
        let s = try published()
        XCTAssertEqual(s.phase, .idle)
        XCTAssertEqual(s.fault, FlowText.notArmed)
        XCTAssertNil(s.lastCommandID)
        XCTAssertEqual(s.generation, 0)
        XCTAssertEqual(speech.beginCalls, 0)
    }

    // MARK: Latency: work that overlaps the user speaking

    /// The rewrite's slow first step is started at mic tap, so by the time the user stops it is already done
    /// and compose finds it warm. (Real savings are the provider's model load or TLS handshake; UNKNOWN
    /// until measured on a device.)
    func testPromptPrewarmFinishesWhileTheUserSpeaksSoComposeFindsItWarm() async throws {
        let c = SlowStartComposer()
        let s = makeSession(composer: c)
        await s.arm()
        await c.waitForPrewarms(1)  // the arm-time one (on-device)
        try channel.send(FlowCommand(kind: .start, mode: .prompt, issuedAt: clock.now))
        s.pollCommand()
        await c.waitForPrewarms(2)  // started by the mic tap, finished before stop
        await waitForPhase(.recording, in: s)
        await s.stop()
        XCTAssertEqual(s.state.phase, .ready)
        XCTAssertEqual(c.composeFoundWarm, [true])
        XCTAssertNil(s.state.result?.fallbackReason)
    }

    func testArmPrewarmsOnDevicePromptAndPlainNeverPrewarms() async throws {
        let c = SlowStartComposer()
        let s = makeSession(composer: c)
        await s.arm()
        await c.waitForPrewarms(1)
        XCTAssertEqual(c.prewarms, [.prompt], "arm readies the on-device Prompt/Auto Prompt model")
        try channel.send(FlowCommand(kind: .start, mode: .plain, issuedAt: clock.now))
        s.pollCommand()
        await s.settled()
        XCTAssertEqual(c.prewarms, [.prompt], "Plain never reaches a provider, so there is nothing to warm")
    }

    func testArmNeverContactsARemoteProviderButAMicTapDoes() async throws {
        settings.value.promptProvider = .openAI
        settings.value.grantConsent(for: .openAI)
        let c = SlowStartComposer()
        let s = makeSession(composer: c)
        await s.arm()
        await s.settled()
        XCTAssertTrue(c.prewarms.isEmpty, "a user who has not dictated yet is invisible to the provider")
        try channel.send(FlowCommand(kind: .start, mode: .prompt, issuedAt: clock.now))
        s.pollCommand()
        await c.waitForPrewarms(1)
        XCTAssertEqual(c.prewarmProviders, [.openAI])
    }

    func testRemoteIsWarmedAgainAfterARewriteWhileTheSessionIsInUse() async throws {
        settings.value.promptProvider = .openAI
        settings.value.grantConsent(for: .openAI)
        let c = SlowStartComposer()
        let s = makeSession(composer: c)
        await s.arm()
        try channel.send(FlowCommand(kind: .start, mode: .prompt, issuedAt: clock.now))
        s.pollCommand()
        await c.waitForPrewarms(1)
        await waitForPhase(.recording, in: s)
        await s.stop()  // rewrite done -> a follow-up warm-up while armed and in use
        await c.waitForPrewarms(2)
        XCTAssertEqual(c.prewarmProviders, [.openAI, .openAI])
    }

    func testCommandStartPrewarmsCommandProvider() async throws {
        let c = SlowStartComposer()
        let s = makeSession(composer: c)
        await s.arm()
        await c.waitForPrewarms(1)
        try channel.send(FlowCommand(kind: .start, mode: .command, issuedAt: clock.now))
        s.pollCommand()
        await c.waitForPrewarms(2)
        XCTAssertTrue(c.prewarms.contains(.command))
    }

    func testArmHandsTheRecognizerTheVocabularyTheFirstUtteranceWillUse() async throws {
        mappings.items = [Mapping(canonical: "Jargon", aliases: [MappingAlias(text: "jargon")])]
        await session.arm()
        _ = try send(.start, mode: .plain)
        await settle()
        XCTAssertEqual(speech.lastVocabulary, ["Jargon"])  // same list `arm` prepared with (FakeMappingEngine.vocabulary)
    }

    // MARK: Prompt / Command

    func testPromptRewritesWithTheRoleAndPublishesTheRewrite() async throws {
        settings.value.promptProvider = .anthropic
        speech.transcript = "write a plan"
        await session.arm()
        _ = try send(.start, mode: .prompt); await settle()
        _ = try send(.stop); await session.stop()
        let s = try published()
        XCTAssertEqual(s.result?.text, "REWRITTEN")
        XCTAssertEqual(s.result?.original, "write a plan")
        XCTAssertNil(s.result?.fallbackReason)
        let request = try XCTUnwrap(composer.requests.first)
        XCTAssertEqual(request.mode, .prompt)
        XCTAssertEqual(request.role?.id, "auto")
        XCTAssertEqual(request.original, "write a plan")
    }

    func testRewriteFailureIsALabelledFallbackNotASuccess() async throws {
        composer.result = .failure(.missingKey(.openAI))
        settings.value.promptProvider = .openAI
        speech.transcript = "write a plan"
        await session.arm()
        _ = try send(.start, mode: .prompt); await settle()
        _ = try send(.stop); await session.stop()
        let r = try XCTUnwrap(published().result)
        XCTAssertEqual(r.text, "write a plan")
        XCTAssertEqual(r.fallbackReason, FlowText.words(for: ComposeError.missingKey(.openAI), provider: .openAI))
        XCTAssertEqual(session.notice, FlowText.rewriteFallbackNotice)
    }

    func testResultStaysInTheAppAfterTheReadyHoldExpires() async throws {
        speech.transcript = "pick up milk"
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        _ = try send(.stop); await session.stop()
        XCTAssertNotNil(try published().result)
        clock.advance(31); session.tick()
        XCTAssertNil(try published().result, "the keyboard-facing result expires with the hold")
        XCTAssertEqual(session.lastResult?.text, "pick up milk", "the app keeps it for Copy")
    }

    func testCommandContextOnlyReachesTheComposerWithConsent() async throws {
        let ctx = CursorContext(before: "Dear Sam,", selected: "thx", after: "")
        for consent in [false, true] {
            settings = MemorySettings(); settings.value.readCursorContext = consent
            composer = FakeComposer(); speech = FakeSpeech()
            channel = try FlowChannel(directory: FileManager.default.temporaryDirectory.appendingPathComponent("c-\(UUID().uuidString)"))
            session = makeSession()
            await session.arm()
            _ = try send(.start, mode: .command, context: ctx); await settle()
            _ = try send(.stop); await session.stop()
            XCTAssertEqual(composer.requests.first?.context, consent ? ctx : nil, "consent=\(consent)")
        }
    }

    // MARK: Failures and lifecycle

    func testNothingHeardIsAFailureNotAnEmptyResult() async throws {
        speech.finishError = .nothingHeard
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        _ = try send(.stop); await session.stop()
        let s = try published()
        XCTAssertEqual(s.phase, .failed)
        XCTAssertEqual(s.fault, FlowText.nothingHeard)
        XCTAssertNil(s.result)
        XCTAssertTrue(history.entries.isEmpty)
    }

    func testMicrophoneDeniedOnArmShowsTheReasonAndStaysIdle() async throws {
        speech.armError = .microphoneDenied
        await session.arm()
        let s = try published()
        XCTAssertEqual(s.phase, .idle)
        XCTAssertEqual(s.fault, FlowText.words(for: SpeechError.microphoneDenied))
        XCTAssertFalse(session.isArming)
    }

    func testBeginFailureNeverShowsRecording() async throws {
        speech.beginError = .audioSession("busy")
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        let s = try published()
        XCTAssertEqual(s.phase, .failed)
        XCTAssertNotNil(s.fault)
    }

    func testEndCommandDisarmsAndIsIdle() async throws {
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        _ = try send(.end)
        let s = try published()
        XCTAssertEqual(s.phase, .idle)
        XCTAssertFalse(speech.isArmed)
        XCTAssertGreaterThanOrEqual(speech.disarmCalls, 1)
        XCTAssertEqual(s.generation, 1)
    }

    func testCancelWhileRecordingStopsTheEngine() async throws {
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        _ = try send(.cancel)
        XCTAssertEqual(try published().phase, .armed)
        XCTAssertGreaterThanOrEqual(speech.cancelCalls, 1)
    }

    func testArmTimeoutEndsTheSessionAndPostsANotice() async throws {
        settings.value.armTimeoutMinutes = 5
        session.updateSettings { _ in }
        await session.arm()
        clock.advance(301)
        session.tick()
        XCTAssertEqual(try published().phase, .idle)
        XCTAssertFalse(speech.isArmed)
        XCTAssertEqual(session.notice, FlowText.sessionTimedOut)
    }

    func testEngineDyingWhileArmedIsReportedNotHidden() async throws {
        await session.arm()
        speech.isArmed = false  // e.g. media services reset the LiveSpeechEngine could not recover from
        session.tick()
        let s = try published()
        XCTAssertEqual(s.phase, .idle)
        XCTAssertEqual(s.fault, FlowText.lostMicrophone)
    }

    func testHeartbeatAdvancesWhileArmed() async throws {
        await session.arm()
        let before = try published()
        clock.advance(2)
        session.tick()
        let after = try published()
        XCTAssertGreaterThan(after.revision, before.revision)
        XCTAssertEqual(after.heartbeat, clock.now)
    }

    func testEndWhileComposingDropsTheLateResult() async throws {
        let gate = Gate()
        composer.gate = gate
        await session.arm()
        _ = try send(.start, mode: .prompt); await settle()
        _ = try send(.stop)
        await waitForPhase(.composing, in: session)
        _ = try send(.end)
        gate.open()  // the composer still answers after the session has ended
        let answered = await waitUntil { self.composer.returned == 1 }
        XCTAssertTrue(answered)
        await settle()  // let the cancelled rewrite finish unwinding
        let s = try published()
        XCTAssertEqual(s.phase, .idle)
        XCTAssertNil(s.result)
        XCTAssertNil(session.lastResult)
    }

    func testLocalStartFromTheAppRecordsWithNoKeyboardOwnerAndKeepsTheResult() async throws {
        await session.start(mode: .plain)
        await settle()
        XCTAssertEqual(try published().phase, .recording)
        XCTAssertNil(try published().lastCommandID)
        await session.stop()
        XCTAssertEqual(try published().phase, .ready)
        XCTAssertEqual(session.lastResult?.text, "hello world")
    }

    func testRouteStartArmsAndStartsInTheRequestedMode() async throws {
        await session.perform(.start(.prompt), trusted: true)
        await settle()
        XCTAssertEqual(try published().phase, .recording)
        XCTAssertEqual(try published().mode, .prompt)
        await session.perform(.end, trusted: false)
        XCTAssertEqual(try published().phase, .idle)
    }

    func testArmRouteShowsSwipeBackAndStartClearsIt() async throws {
        await session.perform(.arm, trusted: false)
        XCTAssertTrue(session.swipeBackPrompt)
        _ = try send(.start, mode: .plain)
        XCTAssertFalse(session.swipeBackPrompt)
    }

    func testHistoryWrittenOnceOnlyWhenEnabled() async throws {
        settings.value.historyEnabled = false
        session.updateSettings { _ in }
        await session.arm()
        _ = try send(.start, mode: .plain); await settle(); _ = try send(.stop); await session.stop()
        XCTAssertTrue(history.entries.isEmpty)

        session.updateSettings { $0.historyEnabled = true }
        _ = try send(.start, mode: .plain); await settle(); _ = try send(.stop); await session.stop()
        XCTAssertEqual(history.entries.count, 1)
        XCTAssertEqual(history.entries.first?.id, session.lastResult?.id)
        // The keyboard consuming (or a replayed consume) never writes history again.
        let id = try XCTUnwrap(session.lastResult?.id)
        _ = try send(.consumed, resultID: id)
        _ = try send(.consumed, resultID: id)
        XCTAssertEqual(history.entries.count, 1)
    }

    func testKeyboardLastSeenIsRecordedForRealCommandsOnly() async throws {
        XCTAssertNil(session.keyboardLastSeenAt)
        _ = try send(.start, mode: .plain, age: 120)  // stale: not evidence of a live keyboard
        XCTAssertNil(session.keyboardLastSeenAt)
        _ = try send(.start, mode: .plain)  // refused (not armed) but a real keyboard command
        XCTAssertEqual(session.keyboardLastSeenAt, clock.now)
    }

    func testStuckFinishHitsTheDeadlineViaTheMachineTick() async throws {
        speech.finishHangs = true
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        _ = try send(.stop)
        await waitForPhase(.transcribing, in: session)
        clock.advance(61)
        session.tick()
        XCTAssertEqual(try published().phase, .failed)
    }

    // MARK: Rewrite failures, deadlines and what stays at rest

    /// A failed Command must not publish its instruction as text to insert.
    func testCommandRewriteFailureIsFailedWithNoResult() async throws {
        composer.result = .failure(.remote(status: 500, message: "boom"))
        speech.transcript = "delete the second paragraph"
        settings.value.historyEnabled = true
        session.updateSettings { _ in }
        await session.arm()
        _ = try send(.start, mode: .command); await settle()
        _ = try send(.stop); await session.stop()
        let s = try published()
        XCTAssertEqual(s.phase, .failed)
        XCTAssertNil(s.result, "nothing for the keyboard to insert")
        XCTAssertTrue(s.fault?.hasPrefix("Command failed. Nothing was inserted.") == true, s.fault ?? "nil")
        XCTAssertNil(session.lastResult)
        XCTAssertTrue(history.entries.isEmpty)
    }

    func testCommandTimeoutIsFailedWithNoResultButPromptTimeoutKeepsLabelledOriginal() async throws {
        for (mode, expectResult) in [(JargonMode.command, false), (.prompt, true)] {
            composer = FakeComposer(); composer.hangs = true
            speech = FakeSpeech(); speech.transcript = "do the thing"
            channel = try FlowChannel(directory: FileManager.default.temporaryDirectory.appendingPathComponent("t-\(UUID().uuidString)"))
            session = makeSession()
            await session.arm()
            _ = try send(.start, mode: mode); await settle()
            _ = try send(.stop)
            await waitForPhase(.composing, in: session)
            clock.advance(91); session.tick()
            let s = try published()
            if expectResult {
                XCTAssertEqual(s.phase, .ready)
                XCTAssertEqual(s.result?.text, "do the thing")
                XCTAssertEqual(s.result?.fallbackReason, FlowText.composeTimeout)
            } else {
                XCTAssertEqual(s.phase, .failed)
                XCTAssertNil(s.result)
            }
        }
    }

    /// A URL can never begin recording; the trusted intent path can.
    func testStartURLOnlyArmsAndNeverRecords() async throws {
        await session.perform(.start(.command), trusted: false)
        await settle()
        let s = try published()
        XCTAssertEqual(s.phase, .armed)
        XCTAssertEqual(s.generation, 0)
        XCTAssertEqual(speech.beginCalls, 0)
        XCTAssertTrue(session.swipeBackPrompt)
    }

    func testPublicHandleOfAStartURLRouteNeverRecords() async throws {
        session.handle(FlowRoute(url: URL(string: "jargon://flow/start?mode=plain")!)!)
        await settle()
        XCTAssertEqual(try published().phase, .armed)
        XCTAssertEqual(speech.beginCalls, 0)
    }

    func testTrustedIntentRouteStillStarts() async throws {
        session.handleTrusted(.start(.plain))
        await settle()
        XCTAssertEqual(try published().phase, .recording)
    }

    /// Cursor context in a command file never stays on disk.
    func testCommandFileIsDeletedAfterItIsRead() async throws {
        await session.arm()
        let ctx = CursorContext(before: "private text", selected: nil, after: "")
        _ = try send(.start, mode: .command, context: ctx)
        XCTAssertNil(try channel.readCommand(), "cursor context must not stay on disk")
    }

    /// Only Command carries cursor context; Prompt never does.
    func testPromptNeverGetsCursorContextEvenWithSelectionAndConsent() async throws {
        settings.value.readCursorContext = true
        session.updateSettings { _ in }
        await session.arm()
        _ = try send(.start, mode: .prompt, context: CursorContext(before: "b", selected: "picked", after: "a")); await settle()
        _ = try send(.stop); await session.stop()
        XCTAssertEqual(composer.requests.count, 1)
        XCTAssertNil(composer.requests.first?.context)
    }

    /// A stuck arm is abandoned at its deadline with a message, and arming can be retried.
    func testArmDeadlineLeavesACleanStateWithAMessage() async throws {
        speech.armHangs = true
        let timer = ManualClock()
        session.deadlineClock = timer
        let task = Task { await session.arm() }
        let waiting = await waitUntil { timer.sleeperCount == 1 }
        XCTAssertTrue(waiting)
        XCTAssertTrue(session.isArming, "the UI can show Starting immediately")
        timer.advance(by: .seconds(session.armDeadline))
        await task.value
        XCTAssertFalse(session.isArming)
        let s = try published()
        XCTAssertEqual(s.phase, .idle)
        XCTAssertEqual(s.fault, FlowText.armTimeout)
        XCTAssertEqual(FlowText.armTimeout, "Couldn't start the microphone. Try again.")
        XCTAssertGreaterThanOrEqual(speech.disarmCalls, 1)
        // and it can be tried again
        speech.armHangs = false
        await session.arm()
        XCTAssertEqual(try published().phase, .armed)
    }

    /// A locked mappings store falls back to the last good copy.
    func testMappingStoreFailureKeepsTheLastGoodCopy() async throws {
        mappings.items = [Mapping(canonical: "Jargon", aliases: [MappingAlias(text: "jargon")])]
        speech.transcript = "open jargon"
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()  // reads the store once
        mappings.failing = true  // phone locks mid-utterance
        _ = try send(.stop); await session.stop()
        XCTAssertEqual(try published().result?.text, "open Jargon", "last good mappings still applied")
    }

    func testMappingStoreFailureWithNoCopyFailsVisiblyInsteadOfSkippingMappings() async throws {
        mappings.failing = true
        await session.arm()
        _ = try send(.start, mode: .plain); await settle()
        let s = try published()
        XCTAssertEqual(s.phase, .failed)
        XCTAssertEqual(s.fault, FlowText.mappingsUnreadable)
        XCTAssertEqual(speech.beginCalls, 0)
    }

    func testUnknownSelectedRoleIsNotSilentlySwapped() async throws {
        session.updateSettings { $0.selectedRoleID = "custom:missing" }
        speech.transcript = "write a plan"
        await session.arm()
        _ = try send(.start, mode: .prompt); await settle()
        _ = try send(.stop); await session.stop()
        let r = try XCTUnwrap(published().result)
        XCTAssertEqual(r.text, "write a plan")
        XCTAssertNotNil(r.fallbackReason)
        XCTAssertTrue(composer.requests.isEmpty)
    }

    /// Copy puts the result on the pasteboard for this device only.
    func testCopyIsLocalOnlyAndExpires() async throws {
        UIPasteboard.general.items = []
        await session.arm()
        _ = try send(.start, mode: .plain); await settle(); _ = try send(.stop); await session.stop()
        session.copyLastResult()
        XCTAssertEqual(UIPasteboard.general.string, "hello world")
        // localOnly and expiration are set through setItems options; the pasteboard does not expose them back.
    }
}

final class DeadlineTests: XCTestCase {
    func testReturnsTheValueBeforeTheDeadline() async throws {
        let v = try await withDeadline(seconds: 5) { 42 }
        XCTAssertEqual(v, 42)
    }

    @MainActor
    func testThrowsWhenWorkIgnoresTheDeadline() async {
        let timer = ManualClock(), release = Gate()
        let racing = Task {
            try await withDeadline(seconds: 5, clock: timer) { () async throws -> Int in
                // A detached task does not inherit cancellation, so this work carries on after the deadline.
                await Task.detached { await release.wait() }.value
                return 1
            }
        }
        let waiting = await waitUntil { timer.sleeperCount == 1 }
        XCTAssertTrue(waiting)
        timer.advance(by: .seconds(5))
        do {
            _ = try await racing.value
            XCTFail("should have timed out")
        } catch is DeadlineExceeded {
        } catch { XCTFail("wrong error \(error)") }
        release.open()
    }

    func testCancellingTheCallerResumesPromptly() async {
        let started = Gate()
        let task = Task {
            try await withDeadline(seconds: 30) { () async throws -> Int in
                started.open(); try await suspendUntilCancelled(); return 1
            }
        }
        await started.wait()
        task.cancel()
        do { _ = try await task.value; XCTFail() } catch is CancellationError {} catch { XCTFail("\(error)") }
    }
}
#endif
