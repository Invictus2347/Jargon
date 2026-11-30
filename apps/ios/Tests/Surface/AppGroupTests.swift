#if JARGON_SESSION_TESTS
import XCTest
import JargonCore

/// The App Group id the code uses is the one the build put in Info.plist (`JARGON_APP_GROUP`), which is also
/// the one in the entitlements.
final class AppGroupTests: XCTestCase {
    func testAppGroupComesFromTheHostBundle() throws {
        let fromPlist = try XCTUnwrap(Bundle.main.object(forInfoDictionaryKey: "JargonAppGroup") as? String)
        XCTAssertTrue(fromPlist.hasPrefix("group."), fromPlist)
        XCTAssertEqual(FlowIPC.appGroup, fromPlist)
    }
}
#endif
