#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
@testable import Jargon

/// "Key works" after a successful test, and across launches.
@MainActor
final class KeyVerificationTests: XCTestCase {
    private var suite = ""
    private var defaults: UserDefaults!

    override func setUp() {
        suite = "key-verification-\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() {
        UserDefaults().removePersistentDomain(forName: suite)
    }

    func testASuccessfulTestSurvivesARelaunch() {
        let first = KeyVerification(defaults: defaults)
        XCTAssertFalse(first.isVerified(.openAI))
        first.markWorks(.openAI)
        XCTAssertTrue(first.isVerified(.openAI))

        let relaunched = KeyVerification(defaults: defaults)
        XCTAssertTrue(relaunched.isVerified(.openAI))
        XCTAssertFalse(relaunched.isVerified(.anthropic), "only the provider that passed")
    }

    func testReplacingOrRemovingTheKeyForgetsTheTestAcrossALaunch() {
        let first = KeyVerification(defaults: defaults)
        first.markWorks(.openAI)
        first.markWorks(.anthropic)
        first.reset(.openAI)
        XCTAssertFalse(KeyVerification(defaults: defaults).isVerified(.openAI))
        XCTAssertTrue(KeyVerification(defaults: defaults).isVerified(.anthropic))
    }

    func testATestThatPassedForAnotherModelNoLongerCounts() {
        defaults.set([ProviderID.openAI.rawValue: "gpt-4.1-mini"], forKey: "keyVerification")
        XCTAssertFalse(KeyVerification(defaults: defaults).isVerified(.openAI))
    }

    func testTheOnDeviceProviderIsNeverMarked() {
        let verification = KeyVerification(defaults: defaults)
        verification.markWorks(.appleOnDevice)
        XCTAssertFalse(verification.isVerified(.appleOnDevice))
    }
}
#endif
