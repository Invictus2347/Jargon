#if os(macOS)
import AVFoundation
import Foundation
import JargonCore
import Speech
import Testing
@testable import JargonSpeech

/// Runs the real recognition path (converter, AsyncStream, SpeechAnalyzer or SFSpeechRecognizer)
/// on the macOS test host with speech synthesized by `say`. No microphone involved.
/// If the host has no installed on-device assets the tests record that and return: UNKNOWN, not PASS.
@Suite struct RecognitionIntegrationTests {
    static let en = Locale(identifier: "en_US")

    private func synthesize(_ phrase: String) throws -> AVAudioFile? {
        guard FileManager.default.isExecutableFile(atPath: "/usr/bin/say") else { return nil }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("jargon-\(UUID().uuidString).aiff")
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/say")
        p.arguments = ["-v", "Samantha", "-o", url.path, phrase]
        try p.run(); p.waitUntilExit()
        guard p.terminationStatus == 0 else { return nil }
        return try AVAudioFile(forReading: url)
    }

    private func stream(_ file: AVAudioFile, chunk: AVAudioFrameCount = 4096, silenceSeconds: Double = 0) throws -> AsyncStream<SendableBuffer> {
        let pipe = AudioPipe()
        let format = file.processingFormat
        while file.framePosition < file.length {
            let buf = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: chunk)!
            try file.read(into: buf, frameCount: chunk)
            if buf.frameLength == 0 { break }
            pipe.push(buf)
        }
        if silenceSeconds > 0 {
            let n = AVAudioFrameCount(format.sampleRate * silenceSeconds)
            let s = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: n)!
            s.frameLength = n
            pipe.push(s)
        }
        pipe.finish()
        return pipe.stream
    }

    @Test func availabilityReportsSomethingTruthful() async {
        let engine = await LiveSpeechEngine()
        let a = await engine.availability(locale: Self.en)
        print("availability(en_US) on macOS host: \(a), SpeechTranscriber.isAvailable=\(SpeechTranscriber.isAvailable)")
        // Unknown locale must never claim readiness.
        let b = await engine.availability(locale: Locale(identifier: "zz_ZZ"))
        if case .ready = b { Issue.record("zz_ZZ reported ready") }
    }

    @Test func speechAnalyzerTranscribesSynthesizedSpeech() async throws {
        guard case .ready(.speechAnalyzer) = await SpeechCapabilities.availability(locale: Self.en),
            let locale = await SpeechCapabilities.analyzerLocale(for: Self.en),
            let file = try synthesize("Hello from Jargon. This is a dictation test.")
        else {
            print("UNKNOWN: SpeechTranscriber assets/host not ready; analyzer path not exercised")
            return
        }
        let partials = PartialBox()
        let backend = AnalyzerBackend(locale: locale, vocabulary: ["Jargon"], onPartial: { partials.add($0) })
        try await backend.start(audio: try stream(file, silenceSeconds: 0.5))
        let text = try await backend.finish()
        print("analyzer transcript: \(text) (partials: \(partials.count))")
        #expect(text.lowercased().contains("dictation"))
        #expect(text.lowercased().contains("hello"))
        #expect(partials.count >= 1)
    }

    @Test func speechAnalyzerHeardNothingInSilence() async throws {
        guard case .ready(.speechAnalyzer) = await SpeechCapabilities.availability(locale: Self.en),
            let locale = await SpeechCapabilities.analyzerLocale(for: Self.en)
        else {
            print("UNKNOWN: SpeechTranscriber not ready; silence path not exercised")
            return
        }
        let pipe = AudioPipe()
        let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48_000, channels: 1, interleaved: false)!
        for _ in 0..<20 {
            let b = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 4800)!
            b.frameLength = 4800
            pipe.push(b)
        }
        pipe.finish()
        let backend = AnalyzerBackend(locale: locale, vocabulary: [], onPartial: { _ in })
        try await backend.start(audio: pipe.stream)
        let text = try await backend.finish()
        print("analyzer silence transcript: '\(text)'")
        #expect(text.isEmpty)
    }

    @Test func emptyAudioFinishesWithoutHangingOrInventing() async throws {
        guard case .ready(.speechAnalyzer) = await SpeechCapabilities.availability(locale: Self.en),
            let locale = await SpeechCapabilities.analyzerLocale(for: Self.en)
        else { return }
        let pipe = AudioPipe(); pipe.finish()
        let backend = AnalyzerBackend(locale: locale, vocabulary: [], onPartial: { _ in })
        try await backend.start(audio: pipe.stream)
        do {
            let text = try await backend.finish()
            #expect(text.isEmpty)
        } catch let e as SpeechError {
            print("empty-audio finish threw: \(e)")
        }
    }

    @Test func installAssetsIsNoOpWhenInstalled() async throws {
        guard case .ready(.speechAnalyzer) = await SpeechCapabilities.availability(locale: Self.en) else { return }
        let last = PartialBox()
        try await SpeechCapabilities.installAssets(locale: Self.en) { last.add("\($0)") }
        #expect(last.all.last == "1.0")
    }
}

final class PartialBox: @unchecked Sendable {
    private let lock = NSLock(); private var items: [String] = []
    func add(_ s: String) { lock.lock(); items.append(s); lock.unlock() }
    var all: [String] { lock.lock(); defer { lock.unlock() }; return items }
    var count: Int { all.count }
}
#endif
