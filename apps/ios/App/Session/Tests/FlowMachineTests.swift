#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
@testable import Jargon

/// Pure state-machine tests: no audio, no files, no real clock.
final class FlowMachineTests: XCTestCase {
    private var now = Date(timeIntervalSince1970: 1_700_000_000)
    private var idCounter: UInt64 = 0

    private func machine(_ tweak: (inout FlowMachineConfig) -> Void = { _ in }, generation: UInt64 = 0, revision: UInt64 = 0) -> FlowMachine {
        var config = FlowMachineConfig()
        tweak(&config)
        return FlowMachine(generation: generation, revision: revision, config: config, now: now) { [unowned self] in
            idCounter += 1
            return UUID(uuidString: String(format: "00000000-0000-0000-0000-%012llu", idCounter))!
        }
    }

    private func armed(_ tweak: (inout FlowMachineConfig) -> Void = { _ in }) -> FlowMachine {
        var m = machine(tweak)
        XCTAssertEqual(m.requestArm(now: now), [.armEngine])
        XCTAssertTrue(m.arming)
        XCTAssertEqual(m.armFinished(error: nil, now: now), [.publish])
        XCTAssertEqual(m.phase, .armed)
        return m
    }

    private func cmd(
        _ kind: FlowCommandKind, mode: JargonMode? = nil, context: CursorContext? = nil,
        resultID: UUID? = nil, age: TimeInterval = 0
    ) -> FlowCommand {
        FlowCommand(kind: kind, mode: mode, context: context, resultID: resultID, issuedAt: now.addingTimeInterval(-age))
    }

    private func advance(_ seconds: TimeInterval) { now = now.addingTimeInterval(seconds) }

    /// armed -> start accepted -> recording
    private func recording(_ m: inout FlowMachine, mode: JargonMode = .plain, context: CursorContext? = nil) -> FlowCommand {
        let start = cmd(.start, mode: mode, context: context)
        let fx = m.receive(start, now: now)
        XCTAssertEqual(fx, [.publish, .beginRecording(generation: m.state.generation, mode: mode)])
        XCTAssertEqual(m.recordingBegan(generation: m.state.generation, now: now), [.publish])
        XCTAssertEqual(m.phase, .recording)
        return start
    }

    // MARK: Happy path

    func testPlainCycleProducesMatchingGenerationAndConsumes() {
        var m = armed()
        let start = recording(&m)
        XCTAssertEqual(m.state.generation, 1)
        XCTAssertEqual(m.state.lastCommandID, start.id)

        XCTAssertEqual(m.receive(cmd(.stop), now: now), [.publish, .finishRecording(generation: 1)])
        XCTAssertEqual(m.phase, .transcribing)

        let fx = m.transcribed(generation: 1, original: "hello world", now: now)
        guard case .resultReady(let result) = fx.last else { return XCTFail("no result: \(fx)") }
        XCTAssertEqual(fx.first, .publish)
        XCTAssertEqual(m.phase, .ready)
        XCTAssertEqual(result.generation, 1)
        XCTAssertEqual(result.text, "hello world")
        XCTAssertNil(result.fallbackReason)
        XCTAssertEqual(m.state.result, result)
        XCTAssertEqual(m.state.lastCommandID, start.id)

        XCTAssertEqual(m.receive(cmd(.consumed, resultID: result.id), now: now), [.publish])
        XCTAssertEqual(m.phase, .armed)
        XCTAssertNil(m.state.result)
    }

    func testRevisionIncreasesByOnePerStampAndGenerationOnlyOnStart() {
        var m = machine(generation: 41, revision: 100)
        XCTAssertEqual(m.stamp(now: now).revision, 101)
        XCTAssertEqual(m.stamp(now: now).revision, 102)
        _ = m.requestArm(now: now); _ = m.armFinished(error: nil, now: now)
        XCTAssertEqual(m.state.generation, 41, "arming does not bump generation")
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.state.generation, 42)
        XCTAssertEqual(m.stamp(now: now).revision, 103)
    }

    // MARK: Refusals and dedupe

    func testKeyboardStartWhileIdleIsRefusedAndDoesNotClaimGeneration() {
        var m = machine()
        let start = cmd(.start, mode: .plain)
        let fx = m.receive(start, now: now)
        XCTAssertEqual(fx, [.publish])
        XCTAssertEqual(m.state.refusedCommandID, start.id, "the keyboard matches the refusal to its own command")
        XCTAssertEqual(m.state.keyboardLastSeenAt, now)
        XCTAssertEqual(m.lastDisposition, .refused(FlowText.notArmed))
        XCTAssertEqual(m.phase, .idle)
        XCTAssertEqual(m.state.generation, 0)
        XCTAssertNil(m.state.lastCommandID, "a refused start must not become the keyboard's generation")
        XCTAssertEqual(m.state.fault, FlowText.notArmed)
    }

    func testDuplicateCommandIDIsIgnored() {
        var m = armed()
        let start = cmd(.start, mode: .plain)
        XCTAssertFalse(m.receive(start, now: now).isEmpty)
        XCTAssertEqual(m.state.generation, 1)
        XCTAssertEqual(m.receive(start, now: now), [])
        XCTAssertEqual(m.lastDisposition, .duplicate)
        XCTAssertEqual(m.state.generation, 1)
    }

    func testStaleCommandIsIgnoredButRemembered() {
        var m = armed()
        let old = cmd(.start, mode: .plain, age: 60)
        XCTAssertEqual(m.receive(old, now: now), [])
        XCTAssertEqual(m.lastDisposition, .stale)
        XCTAssertEqual(m.state.generation, 0)
        XCTAssertEqual(m.receive(old, now: now), [])
        XCTAssertEqual(m.lastDisposition, .duplicate)
    }

    func testStartWhileBusyIsRefusedAndKeepsGeneration() {
        var m = armed()
        _ = recording(&m)
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.lastDisposition, .refused(FlowText.busy))
        XCTAssertEqual(m.state.generation, 1)
        XCTAssertEqual(m.phase, .recording)
    }

    func testStartWhileStartingIsRefused() {
        var m = armed()
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertTrue(m.starting)
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.lastDisposition, .refused(FlowText.busy))
        XCTAssertEqual(m.state.generation, 1)
    }

    func testStopOrCancelOrConsumedWhileArmedDoNothing() {
        var m = armed()
        XCTAssertEqual(m.receive(cmd(.stop), now: now), [])
        XCTAssertEqual(m.receive(cmd(.cancel), now: now), [])
        XCTAssertEqual(m.receive(cmd(.consumed, resultID: UUID()), now: now), [])
        XCTAssertEqual(m.phase, .armed)
    }

    // MARK: Stale async completions

    func testLateResultsFromAnOlderGenerationAreDropped() {
        var m = armed()
        _ = recording(&m)  // generation 1
        _ = m.receive(cmd(.stop), now: now)  // transcribing for 1
        _ = m.receive(cmd(.cancel), now: now)  // user cancels, back to armed
        XCTAssertEqual(m.phase, .armed)
        _ = recording(&m)  // generation 2, recording
        XCTAssertEqual(m.state.generation, 2)

        XCTAssertEqual(m.transcribed(generation: 1, original: "old words", now: now), [])
        XCTAssertEqual(m.lastDisposition, .stale)
        XCTAssertEqual(m.composed(generation: 1, text: "old", provider: .openAI, now: now), [])
        XCTAssertEqual(m.partial("old partial", generation: 1, now: now), [])
        XCTAssertNil(m.state.result)
        XCTAssertEqual(m.phase, .recording)
    }

    func testLateTranscriptAfterCancelIsDroppedEvenForSameGeneration() {
        var m = armed()
        _ = recording(&m)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.receive(cmd(.cancel), now: now)
        XCTAssertEqual(m.transcribed(generation: 1, original: "late", now: now), [])
        XCTAssertNil(m.state.result)
        XCTAssertEqual(m.phase, .armed)
    }

    func testLateComposeAfterEndIsDropped() {
        var m = armed()
        _ = recording(&m, mode: .prompt)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "make a plan", now: now)
        XCTAssertEqual(m.phase, .composing)
        let fx = m.receive(cmd(.end), now: now)
        XCTAssertTrue(fx.contains(.cancelPipeline) && fx.contains(.disarmEngine))
        XCTAssertEqual(m.phase, .idle)
        XCTAssertEqual(m.composed(generation: 1, text: "plan", provider: .openAI, now: now), [])
        XCTAssertNil(m.state.result)
    }

    func testLateBeginForACancelledStartCancelsTheEngine() {
        var m = armed()
        _ = m.receive(cmd(.start, mode: .plain), now: now)  // starting, gen 1
        _ = m.receive(cmd(.cancel), now: now)  // cancelled before the engine began
        XCTAssertEqual(m.recordingBegan(generation: 1, now: now), [.cancelRecording])
        XCTAssertEqual(m.phase, .armed)
    }

    func testResultPublishedOnlyUnderTheGenerationThatProducedIt() {
        var m = armed()
        _ = recording(&m)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "one", now: now)
        let first = m.state.result!
        // A second start clears the old result before the new generation is visible.
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.state.generation, 2)
        XCTAssertNil(m.state.result)
        XCTAssertEqual(m.receive(cmd(.consumed, resultID: first.id), now: now), [], "old result can no longer be consumed")
    }

    func testConsumedMustMatchTheCurrentResultAndWorksOnce() {
        var m = armed()
        _ = recording(&m)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "x", now: now)
        let result = m.state.result!
        XCTAssertEqual(m.receive(cmd(.consumed, resultID: UUID()), now: now), [])
        XCTAssertEqual(m.phase, .ready)
        XCTAssertFalse(m.receive(cmd(.consumed, resultID: result.id), now: now).isEmpty)
        XCTAssertEqual(m.phase, .armed)
        XCTAssertEqual(m.receive(cmd(.consumed, resultID: result.id), now: now), [])
    }

    // MARK: Prompt / Command pipeline

    func testPromptComposesAndPublishesRewrite() {
        var m = armed()
        _ = recording(&m, mode: .prompt)
        _ = m.receive(cmd(.stop), now: now)
        let fx = m.transcribed(generation: 1, original: "  write a plan  ", now: now)
        XCTAssertEqual(fx, [.publish, .compose(generation: 1, mode: .prompt, original: "write a plan", context: nil)])
        XCTAssertEqual(m.phase, .composing)
        let done = m.composed(generation: 1, text: " A detailed plan. ", provider: .anthropic, now: now)
        guard case .resultReady(let r) = done.last else { return XCTFail() }
        XCTAssertEqual(r.text, "A detailed plan.")
        XCTAssertEqual(r.original, "write a plan")
        XCTAssertNil(r.fallbackReason)
        XCTAssertEqual(m.resultProvider, .anthropic)
    }

    func testComposeFailureFallsBackToOriginalAndSaysSo() {
        var m = armed()
        _ = recording(&m, mode: .prompt)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "make it shorter", now: now)
        let fx = m.composeFailed(generation: 1, reason: "OpenAI needs an API key.", now: now)
        guard case .resultReady(let r) = fx.last else { return XCTFail() }
        XCTAssertEqual(r.text, "make it shorter")
        XCTAssertEqual(r.fallbackReason, "OpenAI needs an API key.")
        XCTAssertNil(m.resultProvider)
    }

    func testEmptyComposeIsALabelledFallback() {
        var m = armed()
        _ = recording(&m, mode: .prompt)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "hi", now: now)
        let fx = m.composed(generation: 1, text: "  \n", provider: .openAI, now: now)
        guard case .resultReady(let r) = fx.last else { return XCTFail() }
        XCTAssertEqual(r.text, "hi")
        XCTAssertEqual(r.fallbackReason, FlowText.composeEmpty)
    }

    func testCursorContextIsDroppedWithoutConsentAndForPlain() {
        let ctx = CursorContext(before: "before", selected: "sel", after: "after")
        var off = armed()
        _ = recording(&off, mode: .command, context: ctx)
        _ = off.receive(cmd(.stop), now: now)
        let fx = off.transcribed(generation: 1, original: "fix", now: now)
        XCTAssertEqual(fx.last, .compose(generation: 1, mode: .command, original: "fix", context: nil))

        var plain = armed { $0.allowCursorContext = true }
        _ = recording(&plain, mode: .plain, context: ctx)
        _ = plain.receive(cmd(.stop), now: now)
        let plainFx = plain.transcribed(generation: 1, original: "fix", now: now)
        XCTAssertFalse(plainFx.contains { if case .compose = $0 { true } else { false } }, "Plain never composes")
    }

    func testCursorContextIsPassedWithConsentAndRecapped() {
        var oversized = Data()
        // Bypass the capping initializer the way a decoded command would.
        let json = """
            {"before":"\(String(repeating: "b", count: 5000))","selected":null,"after":"\(String(repeating: "a", count: 3000))"}
            """
        oversized.append(Data(json.utf8))
        let decoded = try! JSONDecoder().decode(CursorContext.self, from: oversized)
        XCTAssertEqual(decoded.before.count, 5000, "decoding bypasses the cap, so the machine must re-apply it")

        var m = armed { $0.allowCursorContext = true }
        _ = recording(&m, mode: .command, context: decoded)
        _ = m.receive(cmd(.stop), now: now)
        let fx = m.transcribed(generation: 1, original: "fix", now: now)
        guard case .compose(_, _, _, let context?) = fx.last else { return XCTFail("no context: \(fx)") }
        XCTAssertEqual(context.before.count, CursorContext.maxBefore)
        XCTAssertEqual(context.after.count, CursorContext.maxAfter)
    }

    func testPromptNeverGetsContextEvenWithASelection() {
        var m = armed { $0.allowCursorContext = true }
        _ = recording(&m, mode: .prompt, context: CursorContext(before: "b", selected: "picked", after: "a"))
        _ = m.receive(cmd(.stop), now: now)
        XCTAssertEqual(
            m.transcribed(generation: 1, original: "x", now: now).last,
            .compose(generation: 1, mode: .prompt, original: "x", context: nil))
    }

    func testCommandComposeFailureEmptyAndTimeoutAreFailedWithNoResult() {
        for how in ["failed", "empty", "timeout"] {
            var m = armed { $0.composeLimit = 90 }
            _ = recording(&m, mode: .command); _ = m.receive(cmd(.stop), now: now)
            _ = m.transcribed(generation: 1, original: "delete everything", now: now)
            switch how {
            case "failed": _ = m.composeFailed(generation: 1, reason: "no network", now: now)
            case "empty": _ = m.composed(generation: 1, text: " ", provider: .openAI, now: now)
            default: advance(91); _ = m.tick(now: now, engineArmed: true)
            }
            XCTAssertEqual(m.phase, .failed, how)
            XCTAssertNil(m.state.result, how)
            XCTAssertTrue(m.state.fault?.hasPrefix("Command failed. Nothing was inserted.") == true, how)
        }
    }

    // MARK: Failures

    func testNothingHeardFailsThenReturnsToArmed() {
        var m = armed()
        _ = recording(&m)
        _ = m.receive(cmd(.stop), now: now)
        XCTAssertEqual(m.transcribed(generation: 1, original: "   ", now: now), [.publish])
        XCTAssertEqual(m.phase, .failed)
        XCTAssertEqual(m.state.fault, FlowText.nothingHeard)
        XCTAssertNil(m.state.result)

        advance(3); XCTAssertEqual(m.phase, .failed); _ = m.tick(now: now, engineArmed: true)
        XCTAssertEqual(m.phase, .failed)
        advance(2); _ = m.tick(now: now, engineArmed: true)
        XCTAssertEqual(m.phase, .armed)
        XCTAssertNil(m.state.fault)
    }

    func testFailedPhaseAcceptsANewStart() {
        var m = armed()
        _ = recording(&m)
        _ = m.receive(cmd(.stop), now: now)
        _ = m.transcriptionFailed(generation: 1, reason: "boom", now: now)
        XCTAssertEqual(m.phase, .failed)
        XCTAssertFalse(m.receive(cmd(.start, mode: .plain), now: now).isEmpty)
        XCTAssertEqual(m.state.generation, 2)
        XCTAssertNil(m.state.fault)
    }

    func testBeginFailureShowsTheReasonAndNeverRecording() {
        var m = armed()
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.recordingFailed(generation: 1, reason: "Microphone access is off.", now: now), [.publish])
        XCTAssertEqual(m.phase, .failed)
        XCTAssertEqual(m.state.fault, "Microphone access is off.")
    }

    func testArmFailureReturnsToIdleWithReasonAndDropsQueuedStart() {
        var m = machine()
        XCTAssertEqual(m.requestStart(StartRequest(mode: .plain, commandID: nil, context: nil), now: now), [.armEngine])
        let fx = m.armFinished(error: "Microphone access is off. Turn it on in Settings > Jargon.", now: now)
        XCTAssertEqual(fx, [.disarmEngine, .publish])
        XCTAssertEqual(m.phase, .idle)
        XCTAssertEqual(m.state.generation, 0, "no start was accepted")
        XCTAssertNotNil(m.state.fault)
    }

    // MARK: Local triggers

    func testLocalStartWhileIdleArmsThenStartsWithNoKeyboardOwner() {
        var m = machine()
        XCTAssertEqual(m.requestStart(StartRequest(mode: .prompt, commandID: nil, context: nil), now: now), [.armEngine])
        XCTAssertEqual(m.phase, .idle)
        XCTAssertTrue(m.arming)
        // a second tap while the permission sheet is up queues nothing extra
        XCTAssertEqual(m.requestStart(StartRequest(mode: .command, commandID: nil, context: nil), now: now), [])
        let fx = m.armFinished(error: nil, now: now)
        XCTAssertEqual(fx, [.publish, .beginRecording(generation: 1, mode: .command)])
        XCTAssertNil(m.state.lastCommandID, "an in-app or intent start is never a keyboard's generation")
    }

    func testKeyboardStartDuringArmingIsRefusedAsNotReady() {
        var m = machine()
        _ = m.requestArm(now: now)
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.lastDisposition, .refused(FlowText.stillArming))
        XCTAssertEqual(m.state.generation, 0)
    }

    func testEndDuringArmingReleasesTheEngineWhenItFinishes() {
        var m = machine()
        _ = m.requestArm(now: now)
        _ = m.end(fault: nil, notice: nil, now: now)
        XCTAssertFalse(m.arming)
        XCTAssertEqual(m.armFinished(error: nil, now: now), [.disarmEngine])
        XCTAssertEqual(m.phase, .idle)
    }

    // MARK: End, cancel

    func testEndDiscardsEverythingAndKeepsCounters() {
        var m = armed()
        _ = recording(&m)
        let fx = m.receive(cmd(.end), now: now)
        XCTAssertEqual(fx, [.cancelPipeline, .cancelRecording, .disarmEngine, .publish])
        XCTAssertEqual(m.phase, .idle)
        XCTAssertEqual(m.state.generation, 1)
        XCTAssertNil(m.state.result); XCTAssertNil(m.state.partialText)
        XCTAssertNil(m.stamp(now: now).armedUntil)
    }

    func testCancelWhileRecordingStopsTheEngineAndReturnsToArmed() {
        var m = armed()
        _ = recording(&m)
        XCTAssertEqual(m.receive(cmd(.cancel), now: now), [.cancelRecording, .publish])
        XCTAssertEqual(m.phase, .armed)
    }

    func testStopBeforeRecordingBeganCancelsTheStart() {
        var m = armed()
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.receive(cmd(.stop), now: now), [.cancelRecording, .publish])
        XCTAssertEqual(m.phase, .armed)
        XCTAssertFalse(m.starting)
    }

    // MARK: Time

    func testArmTimeoutEndsTheSessionOnlyWhenUnused() {
        var m = armed { $0.armTimeout = 300 }
        advance(299)
        XCTAssertFalse(m.tick(now: now, engineArmed: true).contains(.disarmEngine))
        // use extends the window
        _ = recording(&m); _ = m.receive(cmd(.stop), now: now); _ = m.transcribed(generation: 1, original: "x", now: now)
        let resultID = m.state.result?.id
        _ = m.receive(cmd(.consumed, resultID: resultID), now: now)
        advance(299)
        XCTAssertFalse(m.tick(now: now, engineArmed: true).contains(.disarmEngine))
        advance(2)
        let fx = m.tick(now: now, engineArmed: true)
        XCTAssertTrue(fx.contains(.disarmEngine))
        XCTAssertTrue(fx.contains(.notice(FlowText.sessionTimedOut)))
        XCTAssertEqual(m.phase, .idle)
    }

    func testArmedUntilTracksLastUse() {
        var m = armed { $0.armTimeout = 300 }
        let a = m.stamp(now: now)
        XCTAssertEqual(a.armedUntil, now.addingTimeInterval(300))
        advance(100)
        _ = m.requestArm(now: now)
        XCTAssertEqual(m.stamp(now: now).armedUntil, now.addingTimeInterval(300))
    }

    func testRecordingNeverTimesOutOfTheSessionButStopsAtTheCap() {
        var m = armed {
            $0.armTimeout = 60; $0.maxRecording = 120
        }
        _ = recording(&m)
        advance(100)
        XCTAssertFalse(m.tick(now: now, engineArmed: true).contains(.disarmEngine))
        XCTAssertEqual(m.phase, .recording)
        advance(21)
        let fx = m.tick(now: now, engineArmed: true)
        XCTAssertTrue(fx.contains(.finishRecording(generation: 1)))
        XCTAssertEqual(m.phase, .transcribing)
    }

    func testStuckTranscriptionFailsInsteadOfHangingForever() {
        var m = armed { $0.transcribeLimit = 60 }
        _ = recording(&m); _ = m.receive(cmd(.stop), now: now)
        advance(61)
        let fx = m.tick(now: now, engineArmed: true)
        XCTAssertTrue(fx.contains(.cancelPipeline))
        XCTAssertEqual(m.phase, .failed)
        XCTAssertEqual(m.state.fault, FlowText.transcribeTimeout)
    }

    func testStuckComposeFallsBackToTheOriginal() {
        var m = armed { $0.composeLimit = 90 }
        _ = recording(&m, mode: .prompt); _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "words", now: now)
        advance(91)
        let fx = m.tick(now: now, engineArmed: true)
        guard case .resultReady(let r) = fx.last else { return XCTFail("\(fx)") }
        XCTAssertEqual(r.text, "words")
        XCTAssertEqual(r.fallbackReason, FlowText.composeTimeout)
    }

    func testUnconsumedResultIsWithdrawnAfterTheHold() {
        var m = armed { $0.readyHold = 30 }
        _ = recording(&m); _ = m.receive(cmd(.stop), now: now)
        _ = m.transcribed(generation: 1, original: "hi", now: now)
        let id = m.state.result!.id
        advance(29); _ = m.tick(now: now, engineArmed: true)
        XCTAssertNotNil(m.state.result)
        advance(2); _ = m.tick(now: now, engineArmed: true)
        XCTAssertNil(m.state.result)
        XCTAssertEqual(m.phase, .armed)
        XCTAssertEqual(m.receive(cmd(.consumed, resultID: id), now: now), [], "a withdrawn result cannot be consumed")
    }

    func testLostMicrophoneEndsTheSessionWithAFault() {
        var m = armed()
        _ = recording(&m)
        let fx = m.tick(now: now, engineArmed: false)
        XCTAssertTrue(fx.contains(.disarmEngine))
        XCTAssertEqual(m.phase, .idle)
        XCTAssertEqual(m.state.fault, FlowText.lostMicrophone)
    }

    func testHeartbeatEveryTwoSecondsNotEverySecond() {
        var m = armed()
        advance(1)
        XCTAssertEqual(m.tick(now: now, engineArmed: true), [])
        advance(1)
        XCTAssertEqual(m.tick(now: now, engineArmed: true), [.publish])
        _ = m.stamp(now: now)
        advance(1)
        XCTAssertEqual(m.tick(now: now, engineArmed: true), [])
    }

    func testIdleDoesNotHeartbeat() {
        var m = machine()
        advance(10)
        XCTAssertEqual(m.tick(now: now, engineArmed: false), [])
    }

    func testLiveUpdatesAreThrottledAndFlushed() {
        var m = armed { $0.liveInterval = 0.1 }
        _ = recording(&m)
        advance(1)
        XCTAssertEqual(m.partial("hel", generation: 1, now: now), [.publish])
        advance(0.02)
        XCTAssertEqual(m.partial("hello", generation: 1, now: now), [])
        XCTAssertEqual(m.level(0.5, generation: 1, now: now), [])
        XCTAssertTrue(m.hasPendingLive)
        advance(0.1)
        XCTAssertEqual(m.flushLive(now: now), [.publish])
        let s = m.stamp(now: now)
        XCTAssertEqual(s.partialText, "hello")
        XCTAssertEqual(s.level, 0.5, accuracy: 0.001)
        XCTAssertFalse(m.hasPendingLive)
        XCTAssertEqual(m.level(.nan, generation: 1, now: now.addingTimeInterval(1)), [.publish])
        XCTAssertEqual(m.state.level, 0)
    }

    func testFaultFromARefusalClearsByItself() {
        var m = armed { $0.failedHold = 4 }
        _ = recording(&m)
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.state.fault, FlowText.busy)
        advance(5)
        XCTAssertTrue(m.tick(now: now, engineArmed: true).contains(.publish))
        XCTAssertNil(m.state.fault)
    }

    func testCountersRestoreFromAPreviousProcess() {
        var m = machine(generation: 7, revision: 900)
        _ = m.requestArm(now: now); _ = m.armFinished(error: nil, now: now)
        _ = m.receive(cmd(.start, mode: .plain), now: now)
        XCTAssertEqual(m.state.generation, 8)
        XCTAssertEqual(m.stamp(now: now).revision, 901)
    }
}
#endif
