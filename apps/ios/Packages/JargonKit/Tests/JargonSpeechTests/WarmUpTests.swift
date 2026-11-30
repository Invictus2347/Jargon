import Foundation
import JargonCore
import Testing
@testable import JargonSpeech

// No test here depends on wall-clock time: ordering is enforced with awaited signals and gates,
// expiry with an injected clock, and the "work moved off the tap" claim with build counts.

/// Counts events and lets a test await the nth one.
private final class Signal: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    private var waiters: [(Int, CheckedContinuation<Void, Never>)] = []
    var value: Int { lock.withLock { count } }
    func fire() {
        let ready: [CheckedContinuation<Void, Never>] = lock.withLock {
            count += 1
            let (go, keep) = (waiters.filter { $0.0 <= count }, waiters.filter { $0.0 > count })
            waiters = keep
            return go.map(\.1)
        }
        ready.forEach { $0.resume() }
    }
    func wait(for n: Int = 1) async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let done = lock.withLock { () -> Bool in
                if count >= n { return true }
                waiters.append((n, c)); return false
            }
            if done { c.resume() }
        }
    }
}

/// A build that stays unfinished until the test opens it.
private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var open = false
    private var waiters: [CheckedContinuation<Void, Never>] = []
    func pass() async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            let go = lock.withLock { () -> Bool in
                if open { return true }; waiters.append(c); return false
            }
            if go { c.resume() }
        }
    }
    func release() {
        let all = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
            open = true; defer { waiters = [] }; return waiters
        }
        all.forEach { $0.resume() }
    }
}

private final class Log: @unchecked Sendable {
    private let lock = NSLock()
    private var warms: [(String, [String])] = []
    private var discards = 0
    func warm(_ l: Locale, _ v: [String]) { lock.withLock { warms.append((l.identifier, v)) } }
    func discard() { lock.withLock { discards += 1 } }
    var warmCalls: [(String, [String])] { lock.withLock { warms } }
    var discardCount: Int { lock.withLock { discards } }
}

private final class FakeClock: @unchecked Sendable {
    private let lock = NSLock()
    private var instant = ContinuousClock.now
    var now: ContinuousClock.Instant { lock.withLock { instant } }
    func advance(_ d: Duration) { lock.withLock { instant = instant.advanced(by: d) } }
}

private let key = WarmSlot<Int>.Key(locale: "en_US", vocabulary: ["Jargon"])

@Suite struct WarmSlotTests {
    private func slot(ttl: Duration = .seconds(60), clock: FakeClock = FakeClock(), disposed: Signal) -> WarmSlot<Int> {
        WarmSlot<Int>(ttl: ttl, now: { clock.now }, dispose: { _ in disposed.fire() })
    }

    /// The point of the slot: the expensive build has already happened when the tap asks for the value.
    @Test(.timeLimit(.minutes(1))) func aWarmValueIsHandedOutWithoutBuildingAnything() async {
        let built = Signal(), disposed = Signal()
        let s = slot(disposed: disposed)
        s.warm(key) {
            built.fire(); return 7
        }
        await built.wait()  // the build ran during arm, before any tap
        #expect(await s.take(key) == 7)
        #expect(built.value == 1)  // take itself built nothing
    }

    @Test(.timeLimit(.minutes(1))) func withNothingWarmTheCallerGetsNilAndMustBuildItself() async {
        let s = slot(disposed: Signal())
        #expect(await s.take(key) == nil)
    }

    @Test(.timeLimit(.minutes(1))) func takeWhileBuildingJoinsThatBuildInsteadOfStartingASecond() async {
        let started = Signal(), built = Signal(), gate = Gate()
        let s = slot(disposed: Signal())
        s.warm(key) {
            started.fire(); await gate.pass(); built.fire(); return 1
        }
        await started.wait()  // the build is in flight and blocked
        let taker = Task { await s.take(key) }
        gate.release()
        #expect(await taker.value == 1)
        #expect(built.value == 1)  // one build served both
    }

    @Test(.timeLimit(.minutes(1))) func aValueIsSingleUseAndRepeatWarmDoesNotRebuild() async {
        let built = Signal()
        let s = slot(disposed: Signal())
        s.warm(key) {
            built.fire(); return 3
        }
        s.warm(key) {
            built.fire(); return 4
        }
        #expect(await s.take(key) == 3)
        #expect(await s.take(key) == nil)
        #expect(built.value == 1)
    }

    @Test(.timeLimit(.minutes(1))) func aDifferentKeyIsAMissAndReplacingDisposesTheOldValue() async {
        let disposed = Signal()
        let s = slot(disposed: disposed)
        s.warm(key) { 1 }
        let other = WarmSlot<Int>.Key(locale: "en_US", vocabulary: ["Jargon", "Linear"])
        #expect(await s.take(other) == nil)  // vocabulary changed: slow path, never a wrong model
        s.warm(key) { 1 }
        s.warm(other) { 2 }
        await disposed.wait()  // the replaced value is disposed, awaited not slept
        #expect(disposed.value == 1)
        #expect(await s.take(other) == 2)
    }

    @Test(.timeLimit(.minutes(1))) func anExpiredValueIsDisposedNotHandedOut() async {
        let clock = FakeClock(), disposed = Signal(), built = Signal()
        let s = slot(ttl: .seconds(180), clock: clock, disposed: disposed)
        s.warm(key) {
            built.fire(); return 9
        }
        await built.wait()
        clock.advance(.seconds(181))
        #expect(await s.take(key) == nil)
        await disposed.wait()
        #expect(disposed.value == 1)
    }

    @Test(.timeLimit(.minutes(1))) func aValueInsideItsTTLIsStillHandedOut() async {
        let clock = FakeClock(), built = Signal()
        let s = slot(ttl: .seconds(180), clock: clock, disposed: Signal())
        s.warm(key) {
            built.fire(); return 9
        }
        await built.wait()
        clock.advance(.seconds(179))
        #expect(await s.take(key) == 9)
    }

    @Test(.timeLimit(.minutes(1))) func anExpiredEntryIsRebuiltByTheNextWarm() async {
        let clock = FakeClock(), built = Signal()
        let s = slot(ttl: .seconds(10), clock: clock, disposed: Signal())
        s.warm(key) {
            built.fire(); return 1
        }
        await built.wait(for: 1)
        clock.advance(.seconds(11))
        s.warm(key) {
            built.fire(); return 2
        }
        await built.wait(for: 2)
        #expect(await s.take(key) == 2)
    }

    @Test(.timeLimit(.minutes(1))) func aFailedBuildLeavesNothingAndDiscardDisposes() async {
        let disposed = Signal(), built = Signal()
        let s = slot(disposed: disposed)
        s.warm(key) {
            built.fire(); return nil
        }
        #expect(await s.take(key) == nil)
        s.warm(key) {
            built.fire(); return 5
        }
        await built.wait(for: 2)
        s.discard()
        await disposed.wait()
        #expect(disposed.value == 1 && !s.isWarm(key))
    }
}

@MainActor
@Suite struct EngineWarmUpTests {
    private func makeEngine(warmer: SpeechWarmer) -> (LiveSpeechEngine, FakeCapture) {
        let capture = FakeCapture()
        let engine = LiveSpeechEngine(
            capture: capture, permissions: FakePermissions(),
            backendFactory: { _, _, onPartial in FakeBackend(result: .success("hello"), onPartial: onPartial) },
            warmer: warmer)
        return (engine, capture)
    }

    @Test func armPreparesTheRecognizerWithTheSessionsVocabulary() async throws {
        let log = Log()
        let (engine, _) = makeEngine(warmer: SpeechWarmer(warm: { log.warm($0, $1) }, discard: { log.discard() }))
        engine.armLocale = Locale(identifier: "en_US")
        engine.armVocabulary = ["Jargon", "Linear"]
        try await engine.arm()
        #expect(engine.isArmed)
        #expect(log.warmCalls.count == 1)
        #expect(log.warmCalls.first?.0 == "en_US" && log.warmCalls.first?.1 == ["Jargon", "Linear"])
    }

    @Test func eachFinishedOrCancelledUtteranceWarmsTheNextWithWhatItUsed() async throws {
        let log = Log()
        let (engine, capture) = makeEngine(warmer: SpeechWarmer(warm: { log.warm($0, $1) }, discard: { log.discard() }))
        try await engine.arm()
        let before = log.warmCalls.count
        try await engine.begin(locale: Locale(identifier: "fr_FR"), vocabulary: ["Bonjour"], onPartial: { _ in }, onLevel: { _ in })
        capture.deliver(makeFloatBuffer())
        _ = try await engine.finish()
        #expect(log.warmCalls.count == before + 1)
        #expect(log.warmCalls.last?.0 == "fr_FR" && log.warmCalls.last?.1 == ["Bonjour"])

        try await engine.begin(locale: Locale(identifier: "fr_FR"), vocabulary: ["Bonjour"], onPartial: { _ in }, onLevel: { _ in })
        engine.cancel()
        #expect(log.warmCalls.count == before + 2)
    }

    @Test func disarmDiscardsAndDoesNotRewarm() async throws {
        let log = Log()
        let (engine, _) = makeEngine(warmer: SpeechWarmer(warm: { log.warm($0, $1) }, discard: { log.discard() }))
        try await engine.arm()
        try await engine.begin(locale: Locale(identifier: "en_US"), vocabulary: [], onPartial: { _ in }, onLevel: { _ in })
        let warms = log.warmCalls.count
        engine.disarm()
        #expect(log.discardCount >= 1)
        #expect(log.warmCalls.count == warms)  // tearing down the live utterance must not re-prepare
    }

    /// `arm()` returns while the warm-up it started is still unfinished: the hook only starts a task.
    @Test(.timeLimit(.minutes(1))) func armDoesNotWaitForTheWarmUp() async throws {
        let gate = Gate(), started = Signal()
        let warmer = SpeechWarmer(
            warm: { _, _ in
                Task {
                    started.fire(); await gate.pass()
                }
            }, discard: {})
        let (engine, _) = makeEngine(warmer: warmer)
        try await engine.arm()  // would never return if it waited for `gate`
        #expect(engine.isArmed)
        await started.wait()
        gate.release()
    }
}
