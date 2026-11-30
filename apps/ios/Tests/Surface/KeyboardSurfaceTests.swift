#if JARGON_SESSION_TESTS
import XCTest
import UIKit
import JargonCore
@testable import Jargon

/// Keyboard bugs a user hits: stale layout across fields, the mic swallowing a slow press, a leaked controller.
@MainActor
final class TypingModelFieldTests: XCTestCase {
    private func model(_ host: FakeHost) -> TypingModel {
        let typing = TypingModel()
        typing.host = host
        return typing
    }

    func testNumbersPageIsGivenBackWhenLeavingANumericField() {
        let host = FakeHost()
        let typing = model(host)
        host.proxy.keyboardType = .numberPad
        typing.fieldDidChange()
        XCTAssertEqual(typing.page, .numbers)
        host.proxy.keyboardType = .default
        typing.fieldDidChange()
        XCTAssertEqual(typing.page, .letters, "A normal text field must not open on the numbers page")
    }

    func testAPageTheUserChoseIsKeptWhenTheFieldChanges() {
        let host = FakeHost()
        let typing = model(host)
        typing.fieldDidChange()
        typing.setPage(.numbers)
        host.proxy.keyboardType = .emailAddress
        typing.fieldDidChange()
        XCTAssertEqual(typing.page, .numbers)
    }

    func testTypingDoesNotInvalidateTheKeysUntilTheTraitsChange() {
        let host = FakeHost()
        let typing = model(host)
        typing.fieldDidChange()
        let version = typing.traitsVersion
        for _ in 0..<20 { typing.fieldDidChange() }  // what every keystroke's textDidChange does
        XCTAssertEqual(typing.traitsVersion, version)
        host.proxy.returnKeyType = .send
        typing.fieldDidChange()
        XCTAssertEqual(typing.traitsVersion, version + 1)
        XCTAssertEqual(typing.returnTitle, "send")
    }

    func testGlobeKeyFollowsTheSystemInsteadOfTheValueAtLoad() {
        let host = FakeHost()
        let typing = model(host)
        typing.refreshGlobe()
        XCTAssertFalse(typing.needsGlobe)
        host.needsGlobeKey = true
        typing.refreshGlobe()
        XCTAssertTrue(typing.needsGlobe)
        host.needsGlobeKey = false
        typing.fieldDidChange()
        XCTAssertFalse(typing.needsGlobe)
    }
}

final class MicPressTests: XCTestCase {
    func testSlowPressWithNothingInFlightStillStartsDictation() {
        for p in [FlowClient.Presentation.ready, .offline, .noFullAccess, .busyElsewhere] {
            let enabled = p != .busyElsewhere
            XCTAssertEqual(MicPress.forLongPress(presentation: p, micEnabled: enabled), enabled ? .tap : .ignore, "\(p)")
        }
    }

    func testHoldCancelsOnlyOurOwnUtterance() {
        let inFlight: [FlowClient.Presentation] = [
            .starting, .recording(level: 0.2, partial: nil), .transcribing,
            .composing, .autoPrompting(.appleOnDevice)
        ]
        for p in inFlight { XCTAssertEqual(MicPress.forLongPress(presentation: p, micEnabled: true), .cancel, "\(p)") }
    }

    func testSpokenLabelNeverCallsABusyMicReadyToStart() {
        let busy: [FlowClient.Presentation] = [.starting, .transcribing, .composing, .autoPrompting(.openAI), .busyElsewhere, .opening]
        for p in busy { XCTAssertFalse(MicPress.spokenLabel(for: p).hasPrefix("Start dictation"), "\(p)") }
        XCTAssertEqual(MicPress.spokenLabel(for: .recording(level: 0, partial: nil)), "Stop dictation")
        XCTAssertEqual(MicPress.spokenLabel(for: .ready), "Start dictation")
    }
}

@MainActor
final class KeyboardControllerLifetimeTests: XCTestCase {
    /// The root view used to hold the controller (for the globe key) while the controller owned the hosting
    /// controller that owned the root view: a cycle that kept every keyboard instance alive.
    func testControllerAndItsHostedViewsAreReleased() {
        weak var weakController: KeyboardViewController?
        autoreleasepool {
            let controller = KeyboardViewController()
            controller.loadViewIfNeeded()
            controller.view.frame = CGRect(x: 0, y: 0, width: 390, height: 286)
            controller.view.layoutIfNeeded()
            weakController = controller
        }
        XCTAssertNil(weakController)
    }
}
#endif
