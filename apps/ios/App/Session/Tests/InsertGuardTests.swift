#if JARGON_SESSION_TESTS
import XCTest
import JargonCore

/// The keyboard's insert guard: only the keyboard that started an utterance inserts its result. `Keyboard/InsertGuard.swift` is compiled into this target.
final class InsertGuardTests: XCTestCase {
    private let doc = UUID()
    private let otherDoc = UUID()
    private let start = UUID()

    private func state(
        gen: UInt64, last: UUID?, phase: FlowPhase, result: FlowResult? = nil,
        refused: UUID? = nil, fault: String? = nil
    ) -> FlowState {
        var s = FlowState()
        s.generation = gen; s.lastCommandID = last; s.phase = phase; s.result = result
        s.refusedCommandID = refused; s.fault = fault
        return s
    }
    private func result(_ gen: UInt64) -> FlowResult {
        FlowResult(generation: gen, mode: .plain, original: "a", text: "hello")
    }
    /// A guard with a ticket that has learned generation 5.
    private func acknowledged() -> InsertGuard {
        var g = InsertGuard()
        g.begin(startID: start, documentID: doc)
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .recording), documentID: doc), .waiting)
        return g
    }

    func testNoTicketNeverInserts() {
        var g = InsertGuard()
        XCTAssertEqual(g.evaluate(state: state(gen: 1, last: nil, phase: .armed, result: result(1)), documentID: doc), .idle)
    }

    func testUnacknowledgedStartWaitsAndIgnoresOldResult() {
        var g = InsertGuard()
        g.begin(startID: start, documentID: doc)
        XCTAssertEqual(g.evaluate(state: state(gen: 4, last: UUID(), phase: .ready, result: result(4)), documentID: doc), .waiting)
    }

    func testResultWithOtherGenerationIsNotInserted() {
        var g = acknowledged()
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .composing, result: result(4)), documentID: doc), .waiting)
    }

    func testDifferentFieldDropsAndNilDocumentWaits() {
        var g = acknowledged()
        let r = result(5)
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .ready, result: r), documentID: nil), .waiting)
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .ready, result: r), documentID: otherDoc), .drop(.fieldChanged))
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .ready, result: r), documentID: doc), .idle, "ticket is gone")
    }

    func testInsertsAfterOwnStopThenNeverAgain() {
        var g = acknowledged()
        let stop = UUID(); g.own(commandID: stop)
        let r = result(5)
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: stop, phase: .ready, result: r), documentID: doc), .insert(r))
        g.markConsumed(r.id)
        g.clear()
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: stop, phase: .ready, result: r), documentID: doc), .idle)
    }

    func testConsumedIdIsNotInsertedEvenWithNewTicket() {
        var g = acknowledged()
        let r = result(5)
        g.markConsumed(r.id)
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .ready, result: r), documentID: doc), .idle)
    }

    func testAnotherStartSupersedes() {
        var g = acknowledged()
        XCTAssertEqual(g.evaluate(state: state(gen: 6, last: UUID(), phase: .recording), documentID: doc), .drop(.superseded))
    }

    func testRefusedStartDropsWithoutWaiting() {
        var g = InsertGuard()
        g.begin(startID: start, documentID: doc)
        XCTAssertEqual(
            g.evaluate(state: state(gen: 5, last: UUID(), phase: .idle, refused: start, fault: "Busy"), documentID: doc),
            .drop(.refused("Busy")))
    }

    func testFailedNeverInsertsEvenWithAResultPresent() {
        var g = acknowledged()
        let verdict = g.evaluate(state: state(gen: 5, last: start, phase: .failed, result: result(5), fault: "Command failed"), documentID: doc)
        XCTAssertEqual(verdict, .drop(.failed("Command failed")))
    }

    func testArmedAfterProgressWithNoResultIsNothingHeard() {
        var g = acknowledged()
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .armed), documentID: doc), .drop(.nothingHeard))
    }

    func testClearedTicketNeverInserts() {
        var g = acknowledged()
        g.clear()
        XCTAssertEqual(g.evaluate(state: state(gen: 5, last: start, phase: .ready, result: result(5)), documentID: doc), .idle)
    }
}
#endif
