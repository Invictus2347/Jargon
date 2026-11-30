#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
import Speech
@testable import JargonSpeech

/// Opt-in (TEST_RUNNER_JARGON_REAL_AUDIO=1): the production speech engine on real microphone audio.
/// The host plays a spoken phrase through its speakers while this runs; the Simulator hears it through
/// the Mac microphone. Not run by default because it needs that audio and the host's mic grant.
@MainActor
final class RealAudioTests: XCTestCase {
    struct Allow: SpeechPermissions {
        func requestMicrophone() async -> Bool { true }
        func requestSpeech() async -> SpeechPermission { .authorized }
    }

    func testRealMicrophoneProducesTranscript() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["JARGON_REAL_AUDIO"] == "1")
        let locale = Locale(identifier: "en_US")
        let engine = LiveSpeechEngine(
            capture: SessionAudioCapture(), permissions: Allow(),
            backendFactory: LiveBackendFactory.make,
            analyzerPossible: { SpeechTranscriber.isAvailable },
            retryDelays: [.zero, .milliseconds(500), .milliseconds(1500)],
            recognizerCheck: { await SpeechCapabilities.noRecognizerReason(locale: $0) })
        engine.armLocale = locale
        print("REAL-AUDIO availability=\(await engine.availability(locale: locale))")
        try await engine.arm()
        print("REAL-AUDIO armed route=\(engine.inputRouteName ?? "nil")")
        let partials = Partials()
        try await engine.begin(
            locale: locale, vocabulary: ["Jargon"],
            onPartial: { text in partials.set(text) }, onLevel: { _ in })
        try await Task.sleep(for: .seconds(8))
        let transcript = try await engine.finish()
        engine.disarm()
        print("REAL-AUDIO engine=\(transcript.engine) duration=\(transcript.duration) partial=\"\(partials.value)\" text=\"\(transcript.text)\"")
        let words = transcript.text.lowercased()
        XCTAssertTrue(
            words.contains("quick") || words.contains("brown") || words.contains("fox"),
            "expected the played phrase, got \"\(transcript.text)\"")
    }
}

private final class Partials: @unchecked Sendable {
    private let lock = NSLock()
    private var text = ""
    func set(_ value: String) { lock.withLock { text = value } }
    var value: String { lock.withLock { text } }
}
#endif
