@preconcurrency import AVFoundation
import Foundation
import JargonCore
import os
@preconcurrency import Speech

/// One utterance of recognition. Created per `begin`, consumed by `finish` or `cancel`.
/// Audio arrives as an ordered stream (including pre-roll captured while the recognizer
/// was still starting); `finish` is called after that stream has been finished.
protocol RecognitionBackend: AnyObject, Sendable {
    var engine: TranscriberEngine { get }
    func start(audio: AsyncStream<SendableBuffer>) async throws
    /// Final text. Empty string means the recognizer heard nothing. Never invents text.
    func finish() async throws -> String
    func cancel()
}

typealias BackendFactory =
    @MainActor @Sendable (
        _ locale: Locale,
        _ vocabulary: [String],
        _ onPartial: @escaping @Sendable (String) -> Void
    ) async throws -> any RecognitionBackend

/// Which recognizer an utterance uses. Pure, so the policy is testable.
enum BackendChoice: Equatable {
    case analyzer
    /// SFSpeechRecognizer now, and download the SpeechTranscriber assets in the background.
    case sfWhileInstalling
    case sf
    case fail(SpeechError)

    static func decide(
        analyzerStatus: AssetInventory.Status?, sf: SpeechCapabilities.SFState,
        speechAuthorized: Bool, localeName: String
    ) -> BackendChoice {
        switch analyzerStatus {
        case .installed:
            return .analyzer
        case .supported, .downloading:
            if case .ready = sf, speechAuthorized { return .sfWhileInstalling }
            return .fail(.unavailable("Speech for \(localeName) is downloading. Try again in a moment."))
        default:
            break
        }
        switch sf {
        case .unavailable(let reason): return .fail(.unavailable(reason))
        case .ready: return speechAuthorized ? .sf : .fail(.speechDenied)
        }
    }
}

/// At most one background asset install per locale.
final class AssetInstallTracker: Sendable {
    static let shared = AssetInstallTracker()
    private let inFlight = OSAllocatedUnfairLock(initialState: Set<String>())

    func startIfNeeded(locale: Locale) {
        let id = locale.identifier
        let first = inFlight.withLock { $0.insert(id).inserted }
        guard first else { return }
        Task.detached(priority: .utility) {
            _ = try? await SpeechCapabilities.installAssets(locale: locale, progress: { _ in })
            _ = self.inFlight.withLock { $0.remove(id) }
        }
    }
}

enum LiveBackendFactory {
    /// SpeechTranscriber when it is supported and installed; on-device SFSpeechRecognizer while
    /// its assets are still missing (and the install starts in the background); otherwise an
    /// error. No transcript is ever fabricated.
    ///
    /// A prepared analyzer (built at arm time, see `AnalyzerWarmup`) is used when one matches this
    /// locale and vocabulary: it skips the asset lookups and the model load that otherwise sit between
    /// the mic tap and "recording".
    static let make: BackendFactory = { locale, vocabulary, onPartial in
        let vocab = TranscriptText.sanitizeVocabulary(vocabulary)
        if let prepared = await AnalyzerWarmup.slot.take(AnalyzerWarmup.key(locale: locale, vocabulary: vocab)) {
            return AnalyzerBackend(prepared: prepared, locale: prepared.locale, vocabulary: vocab, onPartial: onPartial)
        }
        let supported = await SpeechCapabilities.analyzerLocale(for: locale)
        var status: AssetInventory.Status?
        if let supported { status = await SpeechCapabilities.analyzerStatus(locale: supported) }
        // The SFSpeechRecognizer probe constructs a recognizer; the analyzer path never looks at it.
        let sf: SpeechCapabilities.SFState = status == .installed ? .ready : SpeechCapabilities.sfState(for: locale)
        let choice = BackendChoice.decide(
            analyzerStatus: status,
            sf: sf,
            speechAuthorized: SFSpeechRecognizer.authorizationStatus() == .authorized,
            localeName: SpeechCapabilities.name(of: locale))
        switch choice {
        case .analyzer:
            return AnalyzerBackend(prepared: nil, locale: supported ?? locale, vocabulary: vocab, onPartial: onPartial)
        case .sfWhileInstalling:
            AssetInstallTracker.shared.startIfNeeded(locale: locale)
            return try SFBackend(locale: locale, vocabulary: vocab, onPartial: onPartial)
        case .sf:
            return try SFBackend(locale: locale, vocabulary: vocab, onPartial: onPartial)
        case .fail(let error):
            throw error
        }
    }
}

/// A `SpeechAnalyzer` that has already loaded its models for one locale and vocabulary, waiting for audio.
// The Speech and AVFoundation imports are `@preconcurrency`, so the compiler cannot check this. A prepared analyzer is
// handed over exactly once (`WarmSlot.take`) and is used by one backend afterwards.
struct PreparedAnalyzer: @unchecked Sendable {
    let locale: Locale
    let transcriber: SpeechTranscriber
    let analyzer: SpeechAnalyzer
    let format: AVAudioFormat
}

/// Builds the next utterance's analyzer while the session sits armed or while the previous result is
/// being rewritten, so the model load is not part of the tap-to-recording wait.
enum AnalyzerWarmup {
    /// Long enough for a typical swipe back to the host app; short enough that an analyzer left idle by a
    /// session that went quiet is rebuilt rather than trusted.
    static let ttl: Duration = .seconds(180)

    static let slot = WarmSlot<PreparedAnalyzer>(ttl: ttl, dispose: { await $0.analyzer.cancelAndFinishNow() })

    static func key(locale: Locale, vocabulary: [String]) -> WarmSlot<PreparedAnalyzer>.Key {
        .init(locale: locale.identifier, vocabulary: vocabulary)
    }

    /// Fire and forget. Prepares nothing when the analyzer is unavailable or its assets are not installed
    /// (the SFSpeechRecognizer path has no comparable cost).
    static func warm(locale: Locale, vocabulary: [String]) {
        let vocab = TranscriptText.sanitizeVocabulary(vocabulary)
        slot.warm(key(locale: locale, vocabulary: vocab)) {
            guard let supported = await SpeechCapabilities.analyzerLocale(for: locale),
                await SpeechCapabilities.analyzerStatus(locale: supported) == .installed,
                let parts = try? await parts(locale: supported),
                let analyzer = try? await assemble(parts, vocabulary: vocab)
            else { return nil }
            return PreparedAnalyzer(locale: supported, transcriber: parts.transcriber, analyzer: analyzer, format: parts.format)
        }
    }

    static func discard() { slot.discard() }

    // Unchecked for the same reason as `PreparedAnalyzer`: built in one task and passed on to the backend that uses it.
    struct Parts: @unchecked Sendable {
        let transcriber: SpeechTranscriber
        let format: AVAudioFormat
    }

    static func parts(locale: Locale) async throws -> Parts {
        let transcriber = SpeechCapabilities.makeTranscriber(locale: locale)
        guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber]) else {
            throw SpeechError.unavailable("No compatible audio format for speech recognition.")
        }
        return Parts(transcriber: transcriber, format: format)
    }

    /// Creates the analyzer and loads its models (`prepareToAnalyze`), the expensive part.
    static func assemble(_ parts: Parts, vocabulary: [String]) async throws -> SpeechAnalyzer {
        let analyzer = SpeechAnalyzer(
            modules: [parts.transcriber],
            options: .init(priority: .userInitiated, modelRetention: .lingering))
        do {
            if !vocabulary.isEmpty {
                let context = AnalysisContext()
                context.contextualStrings[.general] = vocabulary
                try await analyzer.setContext(context)
            }
            try await analyzer.prepareToAnalyze(in: parts.format)
        } catch {
            await analyzer.cancelAndFinishNow()
            throw error
        }
        return analyzer
    }
}

// MARK: SpeechAnalyzer + SpeechTranscriber (iOS 26)

// `cancel()` runs on the main actor while `start()` may still be running on another executor, so every mutable
// field lives in `state`, behind one lock. The Speech objects inside it are only ever used through their own
// thread-safe API, which is why the conformance is unchecked.
final class AnalyzerBackend: RecognitionBackend, @unchecked Sendable {
    let engine: TranscriberEngine = .speechAnalyzer
    static let finalizeTimeout: TimeInterval = 10

    private struct State {
        var assembler = TranscriptAssembler()
        var failure: String?
        var analyzer: SpeechAnalyzer?
        var pump: Task<Void, Never>?
        var results: Task<Void, Never>?
        /// Set by `cancel()`. Whatever `start()` creates afterwards is torn down at once.
        var cancelled = false
    }
    private let prepared: PreparedAnalyzer?
    private let locale: Locale
    private let vocabulary: [String]
    private let onPartial: @Sendable (String) -> Void
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(prepared: PreparedAnalyzer? = nil, locale: Locale, vocabulary: [String], onPartial: @escaping @Sendable (String) -> Void) {
        self.prepared = prepared
        self.locale = locale
        self.vocabulary = vocabulary
        self.onPartial = onPartial
    }

    func start(audio: AsyncStream<SendableBuffer>) async throws {
        let parts: AnalyzerWarmup.Parts
        if let prepared {
            parts = .init(transcriber: prepared.transcriber, format: prepared.format)
        } else {
            // The factory has just checked the assets are installed; a missing asset fails `start` below.
            parts = try await AnalyzerWarmup.parts(locale: locale)
        }
        let input = AsyncStream<AnalyzerInput>.makeStream(bufferingPolicy: .unbounded)
        let converter = AudioFormatConverter(outputFormat: parts.format)
        let state = self.state
        // Convert off the audio thread, in order. Output queues until the analyzer starts.
        let pump = Task.detached(priority: .userInitiated) {
            for await item in audio {
                do {
                    if let out = try converter.convert(item.buffer) {
                        input.continuation.yield(AnalyzerInput(buffer: out))
                    }
                } catch {
                    state.withLock { if $0.failure == nil { $0.failure = "\(error)" } }
                }
            }
            if let tail = converter.flush() { input.continuation.yield(AnalyzerInput(buffer: tail)) }
            input.continuation.finish()
        }
        if state.withLock({ s in
            s.pump = pump; return s.cancelled
        }) {
            pump.cancel()
        }
        do {
            let analyzer: SpeechAnalyzer
            if let ready = prepared {
                analyzer = ready.analyzer
            } else {
                analyzer = try await AnalyzerWarmup.assemble(parts, vocabulary: vocabulary)
            }
            adopt(analyzer)
            startResults(parts.transcriber)
            do {
                try await analyzer.start(inputSequence: input.stream)
            } catch  where prepared != nil {
                // An analyzer that sat idle may have gone stale. Build one the slow way rather than fail
                // the utterance; the audio queued in `input` has not been consumed.
                state.withLock { $0.results }?.cancel()
                await analyzer.cancelAndFinishNow()
                let fresh = try await AnalyzerWarmup.parts(locale: locale)
                let rebuilt = try await AnalyzerWarmup.assemble(fresh, vocabulary: vocabulary)
                adopt(rebuilt)
                startResults(fresh.transcriber)
                try await rebuilt.start(inputSequence: input.stream)
            }
        } catch {
            cancel()
            throw SpeechError.recognition("Could not start speech recognition: \(error.localizedDescription)")
        }
    }

    /// Records the analyzer that now owns the utterance, or cancels it when `cancel()` already ran.
    private func adopt(_ analyzer: SpeechAnalyzer) {
        let alreadyCancelled = state.withLock { s in
            s.analyzer = analyzer
            return s.cancelled
        }
        if alreadyCancelled { Task { await analyzer.cancelAndFinishNow() } }
    }

    private func startResults(_ transcriber: SpeechTranscriber) {
        let state = self.state
        let onPartial = self.onPartial
        let results = Task.detached(priority: .userInitiated) {
            do {
                for try await result in transcriber.results {
                    let text = String(result.text.characters)
                    let partial = state.withLock { $0.assembler.apply(text: text, isFinal: result.isFinal) }
                    if let partial { onPartial(partial) }
                }
            } catch {
                state.withLock { $0.failure = error.localizedDescription }
            }
        }
        if state.withLock({ s in
            s.results = results; return s.cancelled
        }) {
            results.cancel()
        }
    }

    func finish() async throws -> String {
        let (analyzer, pump) = state.withLock { ($0.analyzer, $0.pump) }
        guard let analyzer else { throw SpeechError.recognition("Recognition was not started.") }
        await pump?.value
        var timedOut = false
        do {
            try await withDeadline(Self.finalizeTimeout) { try await analyzer.finalizeAndFinishThroughEndOfInput() }
        } catch is DeadlineExceeded {
            timedOut = true
            await analyzer.cancelAndFinishNow()
        } catch {
            state.withLock { if $0.failure == nil { $0.failure = error.localizedDescription } }
            await analyzer.cancelAndFinishNow()
        }
        let results = state.withLock { $0.results }
        if !timedOut { await results?.value } else { results?.cancel() }
        let (text, failure) = state.withLock { ($0.assembler.combined, $0.failure) }
        if text.isEmpty, let failure { throw SpeechError.recognition(failure) }
        return text
    }

    func cancel() {
        let (pump, results, analyzer) = state.withLock { s in
            s.cancelled = true
            return (s.pump, s.results, s.analyzer)
        }
        pump?.cancel()
        results?.cancel()
        if let analyzer { Task { await analyzer.cancelAndFinishNow() } }
    }
}

// MARK: SFSpeechRecognizer on-device fallback

// Same locking rule as `AnalyzerBackend`: `cancel()` can race `start()`, so all mutable state is in `state`.
final class SFBackend: RecognitionBackend, @unchecked Sendable {
    let engine: TranscriberEngine = .sfSpeechOnDevice
    static let finalizeTimeout: TimeInterval = 10
    /// kAFAssistantErrorDomain "No speech detected".
    static let noSpeechCode = 1110

    private struct State {
        var assembler = TranscriptAssembler()
        var done = false
        var error: NSError?
        var waiter: CheckedContinuation<Void, Never>?
        var task: SFSpeechRecognitionTask?
        var pump: Task<Void, Never>?
        /// Set by `cancel()`. Whatever `start()` creates afterwards is torn down at once.
        var cancelled = false
    }
    private let recognizer: SFSpeechRecognizer
    private let request = SFSpeechAudioBufferRecognitionRequest()
    private let requestFormat: AVAudioFormat
    private let onPartial: @Sendable (String) -> Void
    private let state = OSAllocatedUnfairLock(initialState: State())

    init(locale: Locale, vocabulary: [String], onPartial: @escaping @Sendable (String) -> Void) throws {
        guard let recognizer = SFSpeechRecognizer(locale: locale), recognizer.supportsOnDeviceRecognition else {
            throw SpeechError.unavailable("On-device recognition is not available for \(SpeechCapabilities.name(of: locale)).")
        }
        // SFSpeechRecognizer needs one stable format for the whole request.
        guard let format = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false) else {
            throw SpeechError.unavailable("The 16 kHz recognition audio format could not be created.")
        }
        self.recognizer = recognizer
        self.requestFormat = format
        self.onPartial = onPartial
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        request.addsPunctuation = true
        request.contextualStrings = vocabulary
    }

    func start(audio: AsyncStream<SendableBuffer>) async throws {
        let state = self.state
        let onPartial = self.onPartial
        let task = recognizer.recognitionTask(with: request) { result, error in
            let partial: String? = state.withLock { s in
                var changed: String?
                if let result {
                    changed = s.assembler.apply(text: result.bestTranscription.formattedString, isFinal: false)
                    if result.isFinal { s.done = true }
                }
                if let error { s.error = error as NSError; s.done = true }
                return changed
            }
            if let partial { onPartial(partial) }
            let waiter: CheckedContinuation<Void, Never>? = state.withLock { s in
                guard s.done, let w = s.waiter else { return nil }
                s.waiter = nil
                return w
            }
            waiter?.resume()
        }
        let request = self.request
        let converter = AudioFormatConverter(outputFormat: requestFormat)
        let pump = Task.detached(priority: .userInitiated) {
            for await item in audio {
                if let out = try? converter.convert(item.buffer) { request.append(out) }
            }
            if let tail = converter.flush() { request.append(tail) }
        }
        let alreadyCancelled = state.withLock { s in
            s.task = task
            s.pump = pump
            return s.cancelled
        }
        if alreadyCancelled {
            pump.cancel()
            task.cancel()
        }
    }

    func finish() async throws -> String {
        let pump = state.withLock { $0.pump }
        await pump?.value
        request.endAudio()
        let state = self.state
        // Wait for the recognizer's final callback, bounded.
        try? await withDeadline(Self.finalizeTimeout) {
            await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
                let ready = state.withLock { s -> Bool in
                    if s.done { return true }
                    s.waiter = cont
                    return false
                }
                if ready { cont.resume() }
            }
        }
        releaseWaiter()
        state.withLock { $0.task }?.finish()
        let (text, error) = state.withLock { ($0.assembler.combined, $0.error) }
        if !text.isEmpty { return text }
        if let error {
            if error.code == Self.noSpeechCode { return "" }
            throw SpeechError.recognition(error.localizedDescription)
        }
        return ""
    }

    func cancel() {
        let (pump, task) = state.withLock { s in
            s.cancelled = true
            return (s.pump, s.task)
        }
        pump?.cancel()
        task?.cancel()
        releaseWaiter()
    }

    private func releaseWaiter() {
        let waiter: CheckedContinuation<Void, Never>? = state.withLock { s in
            defer { s.waiter = nil }
            return s.waiter
        }
        waiter?.resume()
    }
}
