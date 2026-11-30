import AVFoundation
import JargonTestSupport
import Testing
@testable import JargonSpeech

func makeFloatBuffer(
    rate: Double = 48_000, channels: AVAudioChannelCount = 1, frames: Int = 4_800,
    amplitude: Float = 0.5, frequency: Double = 440
) -> AVAudioPCMBuffer {
    let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: channels, interleaved: false)!
    let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames))!
    buffer.frameLength = AVAudioFrameCount(frames)
    for ch in 0..<Int(channels) {
        for i in 0..<frames {
            buffer.floatChannelData![ch][i] = amplitude * Float(sin(2 * Double.pi * frequency * Double(i) / rate))
        }
    }
    return buffer
}

@Suite struct LevelTests {
    @Test func silenceIsZeroAndFullScaleIsOne() {
        #expect(LevelMath.normalized(rms: 0) == 0)
        #expect(LevelMath.normalized(rms: .nan) == 0)
        #expect(LevelMath.normalized(rms: 1) == 1)
        #expect(LevelMath.normalized(rms: 4) == 1)  // clamps
    }

    @Test func dbScaleIsMonotonicAndMapsMinus20dB() {
        let quiet = LevelMath.normalized(rms: 0.001)
        let mid = LevelMath.normalized(rms: 0.1)
        let loud = LevelMath.normalized(rms: 0.5)
        #expect(quiet < mid && mid < loud)
        #expect(abs(mid - 0.6) < 0.001)  // -20 dBFS with a -50 dB floor
    }

    @Test func bufferLevelMatchesSineRMS() {
        let buffer = makeFloatBuffer(amplitude: 0.5, frequency: 480)  // whole cycles in the buffer
        let expected = LevelMath.normalized(rms: Float(0.5 / 2.0.squareRoot()))
        #expect(abs(LevelMath.level(of: buffer) - expected) < 0.01)
        let silent = makeFloatBuffer(amplitude: 0)
        #expect(LevelMath.level(of: silent) == 0)
    }

    @Test func int16BufferLevel() {
        let format = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: false)!
        let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 1600)!
        buffer.frameLength = 1600
        for i in 0..<1600 { buffer.int16ChannelData![0][i] = i % 2 == 0 ? 16384 : -16384 }  // 0.5 square
        #expect(abs(LevelMath.level(of: buffer) - LevelMath.normalized(rms: 0.5)) < 0.001)
    }

    @Test func throttleLimitsTo30HzAndHoldsPeak() {
        var t = LevelThrottle()
        #expect(t.push(0.2, at: 0.000) == 0.2)  // first value goes straight out
        #expect(t.push(0.9, at: 0.010) == nil)  // throttled, peak remembered
        #expect(t.push(0.4, at: 0.020) == nil)
        #expect(t.push(0.1, at: 0.034) == 0.9)  // >= 1/30 s later: emits the held peak
        #expect(t.push(0.3, at: 0.040) == nil)
        var emitted = 0
        var clock = 1.0
        var t2 = LevelThrottle()
        for _ in 0..<1000 { clock += 0.001; if t2.push(0.5, at: clock) != nil { emitted += 1 } }  // 1 s of 1 kHz callbacks
        #expect((29...31).contains(emitted))
    }
}

@Suite struct TranscriptTextTests {
    @Test func joinAddsOneSpaceOnlyWhereNeeded() {
        #expect(TranscriptText.join(["hello", "world"]) == "hello world")
        #expect(TranscriptText.join(["hello ", "world"]) == "hello world")
        #expect(TranscriptText.join(["hello", " world"]) == "hello world")
        #expect(TranscriptText.join(["hello", ", world"]) == "hello, world")
        #expect(TranscriptText.join(["", "  ", "a"]) == "a")
        #expect(TranscriptText.join([]) == "")
    }

    @Test func assemblerReplacesVolatileAndKeepsFinals() {
        var a = TranscriptAssembler()
        #expect(a.apply(text: "hel", isFinal: false) == "hel")
        #expect(a.apply(text: "hello wor", isFinal: false) == "hello wor")
        #expect(a.apply(text: "hello wor", isFinal: false) == nil)  // unchanged: no callback
        #expect(a.apply(text: "Hello world.", isFinal: true) == "Hello world.")
        #expect(a.volatile == "")
        #expect(a.apply(text: "next", isFinal: false) == "Hello world. next")
        #expect(a.apply(text: "next thing", isFinal: true) == "Hello world. next thing")
        #expect(a.finalText == "Hello world. next thing")
    }

    @Test func emptyFinalDoesNotInventText() {
        var a = TranscriptAssembler()
        _ = a.apply(text: "   ", isFinal: true)
        #expect(a.finalText.isEmpty)
        #expect(a.combined.isEmpty)
    }

    @Test func vocabularyIsTrimmedDedupedAndBounded() {
        let out = TranscriptText.sanitizeVocabulary(["  Jargon ", "jargon", "", "Kubernetes", String(repeating: "x", count: 101)])
        #expect(out == ["Jargon", "Kubernetes"])
        let many = (0..<300).map { "word\($0)" }
        #expect(TranscriptText.sanitizeVocabulary(many).count == 100)
    }
}

@Suite struct ConverterTests {
    private func int16Mono16k() -> AVAudioFormat {
        AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true)!
    }

    @Test func resamplesStereo48kFloatToMono16kInt16() throws {
        let converter = AudioFormatConverter(outputFormat: int16Mono16k())
        var total = 0
        for _ in 0..<10 {  // 10 x 100 ms
            if let out = try converter.convert(makeFloatBuffer(rate: 48_000, channels: 2, frames: 4_800)) {
                #expect(out.format == int16Mono16k())
                total += Int(out.frameLength)
            }
        }
        // The resampler holds back ~15 ms of delay until flushed.
        #expect((15_600...16_100).contains(total))
        total += Int(converter.flush()?.frameLength ?? 0)
        #expect((15_950...16_100).contains(total))
    }

    @Test func preservesAmplitude() throws {
        let converter = AudioFormatConverter(outputFormat: int16Mono16k())
        _ = try converter.convert(makeFloatBuffer(rate: 48_000, frames: 4_800))  // priming
        let out = try #require(try converter.convert(makeFloatBuffer(rate: 48_000, frames: 4_800, amplitude: 0.5, frequency: 480)))
        let expected = LevelMath.normalized(rms: Float(0.5 / 2.0.squareRoot()))
        #expect(abs(LevelMath.level(of: out) - expected) < 0.03)
    }

    @Test func sameFormatPassesThrough() throws {
        let buffer = makeFloatBuffer(rate: 16_000, frames: 1600)
        let converter = AudioFormatConverter(outputFormat: buffer.format)
        #expect(try converter.convert(buffer) === buffer)
    }

    @Test func survivesInputFormatChangeMidStream() throws {
        // AirPods connect: the tap goes from 48 kHz stereo to 16 kHz mono.
        let converter = AudioFormatConverter(outputFormat: int16Mono16k())
        _ = try converter.convert(makeFloatBuffer(rate: 48_000, channels: 2, frames: 4_800))
        let out = try #require(try converter.convert(makeFloatBuffer(rate: 16_000, channels: 1, frames: 1_600)))
        #expect(out.format == int16Mono16k())
        #expect(out.frameLength > 1_000)
    }

    @Test func copyIsIndependentOfSource() throws {
        let src = makeFloatBuffer(frames: 480, amplitude: 0.5)
        let copy = try #require(src.jargonCopy())
        src.floatChannelData![0][10] = 99
        #expect(copy.frameLength == 480)
        #expect(copy.floatChannelData![0][10] != 99)
    }
}

@Suite struct RouterTests {
    @Test func dropsBuffersUntilAttachedThenCountsDuration() {
        let router = BufferRouter()
        let received = Counter()
        router.handle(makeFloatBuffer())  // armed, not recording: discarded
        router.attach(.init(onBuffer: { _ in received.add() }, onLevel: { _ in }))
        router.handle(makeFloatBuffer(rate: 48_000, frames: 4_800))
        router.handle(makeFloatBuffer(rate: 48_000, frames: 4_800))
        let seconds = router.detach()
        router.handle(makeFloatBuffer())  // detached again: discarded
        #expect(received.value == 2)
        #expect(abs(seconds - 0.2) < 0.001)
    }

    @Test func deadlineReturnsFirstResult() async throws {
        let v = try await withDeadline(1) { 42 }
        #expect(v == 42)
    }

    @MainActor
    @Test func deadlineFiresWhenTheOperationNeverFinishes() async throws {
        let clock = ManualClock(), gate = Gate()
        let racing = Task {
            try await withDeadline(5, clock: clock) {
                await gate.wait(); return 1
            }
        }
        #expect(await waitUntil { clock.sleeperCount == 1 })
        clock.advance(by: .seconds(5))
        await #expect(throws: DeadlineExceeded.self) { try await racing.value }
        gate.open()
    }
}

final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func add() { lock.lock(); n += 1; lock.unlock() }
    var value: Int { lock.lock(); defer { lock.unlock() }; return n }
}
