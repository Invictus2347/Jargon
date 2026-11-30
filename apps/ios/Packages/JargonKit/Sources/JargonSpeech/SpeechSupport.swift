@preconcurrency import AVFoundation
import Foundation
import os

// MARK: Level math

/// Pure helpers behind the 0...1 level meter.
enum LevelMath {
    /// dBFS value that maps to 0. Quieter than this reads as silence.
    static let floorDB: Float = -50

    static func rms(_ samples: UnsafeBufferPointer<Float>) -> Float {
        guard !samples.isEmpty else { return 0 }
        var sum: Float = 0
        for s in samples { sum += s * s }
        return (sum / Float(samples.count)).squareRoot()
    }

    /// Maps a linear RMS (full scale = 1.0) to 0...1 on a dB scale.
    static func normalized(rms: Float) -> Float {
        guard rms.isFinite, rms > 0 else { return 0 }
        let db = 20 * log10(rms)
        return min(1, max(0, (db - floorDB) / -floorDB))
    }

    /// Level of the first channel of a PCM buffer (float32, int16 or int32).
    static func level(of buffer: AVAudioPCMBuffer) -> Float {
        let n = Int(buffer.frameLength)
        guard n > 0 else { return 0 }
        if let data = buffer.floatChannelData {
            return normalized(rms: rms(UnsafeBufferPointer(start: data[0], count: n)))
        }
        if let data = buffer.int16ChannelData {
            var sum: Float = 0
            for i in 0..<n { let v = Float(data[0][i]) / 32768; sum += v * v }
            return normalized(rms: (sum / Float(n)).squareRoot())
        }
        if let data = buffer.int32ChannelData {
            var sum: Float = 0
            for i in 0..<n { let v = Float(data[0][i]) / 2_147_483_648; sum += v * v }
            return normalized(rms: (sum / Float(n)).squareRoot())
        }
        return 0
    }
}

/// Limits level callbacks to ~30 Hz. Holds the peak between emissions so short
/// syllables are not lost to the throttle.
struct LevelThrottle {
    var minInterval: TimeInterval
    private var lastEmit: TimeInterval?
    private var peak: Float = 0

    init(minInterval: TimeInterval = 1.0 / 30.0) { self.minInterval = minInterval }

    /// Returns the value to emit now, or nil when throttled.
    mutating func push(_ level: Float, at time: TimeInterval) -> Float? {
        peak = max(peak, level)
        if let last = lastEmit, time - last < minInterval { return nil }
        lastEmit = time
        defer { peak = 0 }
        return peak
    }
}

// MARK: Transcript text

enum TranscriptText {
    /// Joins recognizer segments, adding a single space only where neither side has one.
    static func join(_ parts: [String]) -> String {
        var out = ""
        for part in parts where !part.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            if out.isEmpty { out = part; continue }
            let glued =
                (out.last?.isWhitespace ?? false)
                || (part.first?.isWhitespace ?? false)
                || (part.first.map { ".,;:!?".contains($0) } ?? false)
            out += glued ? part : " " + part
        }
        return out.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Mapping vocabulary for recognition bias: trimmed, de-duplicated (case-insensitive),
    /// bounded. Apple recommends staying under about 100 phrases.
    static func sanitizeVocabulary(_ words: [String], limit: Int = 100, maxLength: Int = 100) -> [String] {
        var seen = Set<String>()
        var out: [String] = []
        for w in words {
            let t = w.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !t.isEmpty, t.count <= maxLength else { continue }
            guard seen.insert(t.lowercased()).inserted else { continue }
            out.append(t)
            if out.count == limit { break }
        }
        return out
    }
}

/// Merges volatile (replaceable) and final (permanent) recognizer results.
struct TranscriptAssembler {
    private(set) var finals: [String] = []
    private(set) var volatile: String = ""
    private var lastReported = ""

    /// Applies a result. Returns the combined text when it changed, else nil.
    mutating func apply(text: String, isFinal: Bool) -> String? {
        if isFinal {
            if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { finals.append(text) }
            volatile = ""
        } else {
            volatile = text
        }
        let now = combined
        guard now != lastReported else { return nil }
        lastReported = now
        return now
    }

    var combined: String { TranscriptText.join(finals + [volatile]) }
    var finalText: String { TranscriptText.join(finals) }
}

// MARK: Buffers

/// A tap buffer handed to another task. Unchecked (AVFoundation is imported `@preconcurrency`): it is always a
/// private copy made in the tap callback, so the receiver is its only owner.
struct SendableBuffer: @unchecked Sendable { let buffer: AVAudioPCMBuffer }

extension AVAudioPCMBuffer {
    /// Deep copy. Tap buffers must not be retained past the callback.
    func jargonCopy() -> AVAudioPCMBuffer? {
        guard let copy = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: frameLength) else { return nil }
        copy.frameLength = frameLength
        let src = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: audioBufferList))
        let dst = UnsafeMutableAudioBufferListPointer(copy.mutableAudioBufferList)
        for i in 0..<min(src.count, dst.count) {
            guard let s = src[i].mData, let d = dst[i].mData else { continue }
            memcpy(d, s, Int(min(src[i].mDataByteSize, dst[i].mDataByteSize)))
        }
        return copy
    }
}

/// Converts tap buffers to a fixed recognizer format. Rebuilds the converter if the
/// input format changes mid-stream (AirPods connect: 48 kHz mic becomes 16/24 kHz HFP).
/// Not thread-safe: use from one task. Sendable only so that task can be created after construction.
final class AudioFormatConverter: @unchecked Sendable {
    let outputFormat: AVAudioFormat
    private var converter: AVAudioConverter?
    private var inputFormat: AVAudioFormat?

    init(outputFormat: AVAudioFormat) { self.outputFormat = outputFormat }

    struct ConversionError: Error, CustomStringConvertible { let description: String }

    /// Returns nil when the converter produced no frames yet (rate-conversion priming).
    func convert(_ buffer: AVAudioPCMBuffer) throws -> AVAudioPCMBuffer? {
        if buffer.format == outputFormat { return buffer }
        if converter == nil || inputFormat != buffer.format {
            guard let c = AVAudioConverter(from: buffer.format, to: outputFormat) else {
                throw ConversionError(description: "No converter from \(buffer.format) to \(outputFormat)")
            }
            converter = c
            inputFormat = buffer.format
        }
        guard let converter else { return nil }
        let ratio = outputFormat.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 64
        guard let out = AVAudioPCMBuffer(pcmFormat: outputFormat, frameCapacity: capacity) else { return nil }
        var nsError: NSError?
        // The converter calls the input block synchronously on this thread, so nothing else touches this flag.
        nonisolated(unsafe) var supplied = false
        let status = converter.convert(to: out, error: &nsError) { _, inputStatus in
            if supplied { inputStatus.pointee = .noDataNow; return nil }
            supplied = true
            inputStatus.pointee = .haveData
            return buffer
        }
        if status == .error { throw ConversionError(description: nsError?.localizedDescription ?? "Audio conversion failed") }
        return out.frameLength > 0 ? out : nil
    }

    /// Drains the sample-rate converter's internal delay (about 15 ms) at end of input so the
    /// last phoneme is not clipped.
    func flush() -> AVAudioPCMBuffer? {
        guard let converter, let out = AVAudioPCMBuffer(pcmFormat: outputFormat, frameCapacity: 4096) else { return nil }
        var nsError: NSError?
        let status = converter.convert(to: out, error: &nsError) { _, inputStatus in
            inputStatus.pointee = .endOfStream
            return nil
        }
        return status != .error && out.frameLength > 0 ? out : nil
    }
}

// MARK: Routing the tap

/// Receives every tap buffer on the audio thread. With no sink attached the buffer
/// is dropped: nothing is stored while merely armed.
final class BufferRouter: Sendable {
    struct Sink {
        let onBuffer: @Sendable (AVAudioPCMBuffer) -> Void
        let onLevel: @Sendable (Float) -> Void
    }
    private struct State {
        var sink: Sink?
        var throttle = LevelThrottle()
        var frames: Int64 = 0
        var sampleRate: Double = 0
    }
    private let state = OSAllocatedUnfairLock(initialState: State())

    var isAttached: Bool { state.withLock { $0.sink != nil } }

    func attach(_ sink: Sink) {
        state.withLock { $0 = State(sink: sink, throttle: LevelThrottle(), frames: 0, sampleRate: 0) }
    }

    /// Detaches and returns the audio duration that passed through the sink.
    @discardableResult
    func detach() -> TimeInterval {
        state.withLock { s in
            defer { s.sink = nil }
            return s.sampleRate > 0 ? Double(s.frames) / s.sampleRate : 0
        }
    }

    func handle(_ buffer: AVAudioPCMBuffer) {
        guard let sink = state.withLock({ $0.sink }) else { return }
        let level = LevelMath.level(of: buffer)
        let now = ProcessInfo.processInfo.systemUptime
        let frames = Int64(buffer.frameLength)
        let rate = buffer.format.sampleRate
        let emit: Float? = state.withLock { s in
            s.frames += frames
            s.sampleRate = rate
            return s.throttle.push(level, at: now)
        }
        sink.onBuffer(buffer)
        if let emit { sink.onLevel(emit) }
    }
}

/// Utterance audio queue: pre-roll between tap-on and recognizer-ready is kept, in order.
final class AudioPipe: Sendable {
    let stream: AsyncStream<SendableBuffer>
    private let continuation: AsyncStream<SendableBuffer>.Continuation
    init() {
        let made = AsyncStream<SendableBuffer>.makeStream(bufferingPolicy: .unbounded)
        stream = made.stream
        continuation = made.continuation
    }
    func push(_ buffer: AVAudioPCMBuffer) {
        if let copy = buffer.jargonCopy() { continuation.yield(SendableBuffer(buffer: copy)) }
    }
    func finish() { continuation.finish() }
}

// MARK: Deadline

struct DeadlineExceeded: Error {}

/// Races `op` against a timer without waiting for `op` to honor cancellation. `clock` drives the timer.
/// Unlike the app's `withDeadline`, the loser is left running on purpose: a capture start that outlives its
/// deadline must be allowed to return so that its caller can tear down what it set up, and the caller's own
/// cancellation is not forwarded.
func withDeadline<T: Sendable>(_ seconds: TimeInterval, clock: any Clock<Duration> = ContinuousClock(), _ op: @escaping @Sendable () async throws -> T)
    async throws -> T
{
    try await withCheckedThrowingContinuation { (cont: CheckedContinuation<T, Error>) in
        let gate = OSAllocatedUnfairLock(initialState: false)
        @Sendable func resume(_ result: Result<T, Error>) {
            let first = gate.withLock { done -> Bool in
                if done { return false }
                done = true
                return true
            }
            if first { cont.resume(with: result) }
        }
        let timer = Task {
            try? await clock.sleep(for: .seconds(seconds))
            resume(.failure(DeadlineExceeded()))
        }
        Task {
            do { resume(.success(try await op())) } catch { resume(.failure(error)) }
            timer.cancel()
        }
    }
}
