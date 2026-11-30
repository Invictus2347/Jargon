#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
@testable import Jargon

final class KeyboardModeChoiceTests: XCTestCase {
    private func resolve(_ last: JargonMode?, _ basis: JargonMode?, _ appDefault: JargonMode) -> KeyboardModeChoice.Result {
        KeyboardModeChoice.resolve(lastMode: last, basedOnDefault: basis, appDefault: appDefault)
    }

    func testFirstUseTakesTheAppDefault() {
        XCTAssertEqual(resolve(nil, nil, .prompt), .init(mode: .prompt, basedOnDefault: .prompt))
    }

    func testAChangedAppDefaultReachesAKeyboardThatWasAlreadyActivated() {
        // Activated once under default Plain (which saved Plain as the last mode); the app default then moves to Prompt.
        XCTAssertEqual(resolve(.plain, .plain, .prompt), .init(mode: .prompt, basedOnDefault: .prompt))
    }

    func testAChangedDefaultOverridesAnEarlierManualPickToo() {
        XCTAssertEqual(resolve(.command, .plain, .prompt), .init(mode: .prompt, basedOnDefault: .prompt))
    }

    func testWhileTheDefaultIsUnchangedTheUsersOwnPickStays() {
        XCTAssertEqual(resolve(.command, .plain, .plain), .init(mode: .command, basedOnDefault: .plain))
    }

    func testAKeyboardFromBeforeTrackingKeepsItsPickAndStartsTracking() {
        XCTAssertEqual(resolve(.command, nil, .plain), .init(mode: .command, basedOnDefault: .plain))
    }

    func testTheSequenceAcrossActivations() {
        var last: JargonMode?, basis: JargonMode?
        func activate(default d: JargonMode) -> JargonMode {
            let r = resolve(last, basis, d); last = r.mode; basis = r.basedOnDefault; return r.mode
        }
        XCTAssertEqual(activate(default: .plain), .plain)
        last = .command  // the user picks Command on the keyboard
        XCTAssertEqual(activate(default: .plain), .command)  // still Command next time
        XCTAssertEqual(activate(default: .prompt), .prompt)  // default changed in the app -> respected
        XCTAssertEqual(activate(default: .prompt), .prompt)  // and stable afterwards
    }
}
#endif
