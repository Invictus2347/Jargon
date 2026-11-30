#if os(iOS)
import Foundation
import JargonCore
import Speech
import Testing
@testable import JargonSpeech

/// Records what the iOS runtime (simulator or device) says about speech support.
/// Does not call arm(): that would raise a permission prompt in a test host.
@Suite struct SimulatorProbeTests {
    @Test @MainActor func recordsAvailability() async {
        let engine = LiveSpeechEngine()
        let a = await engine.availability(locale: Locale(identifier: "en_US"))
        let analyzerLocale = await SpeechCapabilities.analyzerLocale(for: Locale(identifier: "en_US"))
        print(
            "PROBE availability=\(a) SpeechTranscriber.isAvailable=\(SpeechTranscriber.isAvailable) analyzerLocale=\(String(describing: analyzerLocale)) sf=\(SpeechCapabilities.sfState(for: Locale(identifier: "en_US"))) armed=\(engine.isArmed)"
        )
        // Never ready for a locale nobody supports.
        let b = await engine.availability(locale: Locale(identifier: "zz_ZZ"))
        if case .ready = b { Issue.record("zz_ZZ reported ready") }
        #expect(engine.status == .disarmed)
    }
}
#endif
