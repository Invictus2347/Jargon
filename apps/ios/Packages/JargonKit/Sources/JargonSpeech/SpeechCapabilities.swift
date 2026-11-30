@preconcurrency import AVFoundation
import Foundation
import JargonCore
import os
@preconcurrency import Speech

/// What this device can recognize on-device, and how to install what is missing.
enum SpeechCapabilities {
    /// The transcriber locale equivalent to `locale`, or nil when SpeechTranscriber
    /// cannot be used for it on this device (simulator, unsupported hardware or locale).
    static func analyzerLocale(for locale: Locale) async -> Locale? {
        guard SpeechTranscriber.isAvailable else { return nil }
        // The supported-locale list is fixed for the life of the process, and `arm()`, every utterance and
        // the warm-up all ask. Only a hit is remembered, so a miss is re-checked.
        let id = locale.identifier
        if let hit = resolvedLocales.withLock({ $0[id] }) { return hit }
        guard let supported = await SpeechTranscriber.supportedLocale(equivalentTo: locale) else { return nil }
        resolvedLocales.withLock { $0[id] = supported }
        return supported
    }

    private static let resolvedLocales = OSAllocatedUnfairLock(initialState: [String: Locale]())

    static func makeTranscriber(locale: Locale) -> SpeechTranscriber {
        SpeechTranscriber(
            locale: locale, transcriptionOptions: [],
            reportingOptions: [.volatileResults], attributeOptions: [])
    }

    static func analyzerStatus(locale: Locale) async -> AssetInventory.Status {
        await AssetInventory.status(forModules: [makeTranscriber(locale: locale)])
    }

    enum SFState: Equatable {
        case ready
        case unavailable(String)
    }

    /// Authorization is checked first: before the user answers the prompt,
    /// `supportsOnDeviceRecognition` can read false, which must not become "not available on this device".
    static func sfState(for locale: Locale) -> SFState {
        switch SFSpeechRecognizer.authorizationStatus() {
        case .notDetermined: return .unavailable("Allow speech recognition first.")
        case .denied: return .unavailable("Speech recognition is turned off for Jargon in Settings.")
        case .restricted: return .unavailable("Speech recognition is restricted on this iPhone.")
        default: break
        }
        guard let recognizer = SFSpeechRecognizer(locale: locale) else {
            return .unavailable("Speech recognition does not support \(name(of: locale)).")
        }
        guard recognizer.supportsOnDeviceRecognition else {
            return .unavailable("On-device recognition for \(name(of: locale)) is not available on this device. Jargon never sends audio off the iPhone.")
        }
        guard recognizer.isAvailable else {
            return .unavailable("Speech recognition is not available right now.")
        }
        return .ready
    }

    /// Nil when at least one recognizer can run for `locale` (assets may still need to download).
    /// Otherwise the reason none can. Used so `arm()` does not turn the microphone on for nothing.
    static func noRecognizerReason(locale: Locale) async -> String? {
        if await analyzerLocale(for: locale) != nil { return nil }
        switch sfState(for: locale) {
        case .ready: return nil
        case .unavailable(let reason): return reason
        }
    }

    static func availability(locale: Locale) async -> TranscriberAvailability {
        if let supported = await analyzerLocale(for: locale) {
            switch await analyzerStatus(locale: supported) {
            case .installed: return .ready(.speechAnalyzer)
            case .supported, .downloading: return .needsAssets(.speechAnalyzer)
            case .unsupported: break
            @unknown default: break
            }
        }
        switch sfState(for: locale) {
        case .ready: return .ready(.sfSpeechOnDevice)
        case .unavailable(let reason): return .unavailable(reason)
        }
    }

    /// Downloads and installs SpeechTranscriber assets, reporting 0...1.
    static func installAssets(locale: Locale, progress: @escaping @Sendable (Double) -> Void) async throws {
        guard let supported = await analyzerLocale(for: locale) else {
            // Nothing to install for the SFSpeechRecognizer path; surface why if it is unusable too.
            if case .unavailable(let reason) = sfState(for: locale) { throw SpeechError.unavailable(reason) }
            progress(1)
            return
        }
        let transcriber = makeTranscriber(locale: supported)
        do {
            if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
                let watcher = ProgressWatcher(request.progress)
                let poll = Task {
                    while !Task.isCancelled {
                        progress(min(0.99, watcher.fraction))
                        try? await Task.sleep(for: .milliseconds(100))
                    }
                }
                defer { poll.cancel() }
                try await request.downloadAndInstall()
            }
            // Keep the locale's assets resident so they are not evicted. Best effort: the
            // reservation limit is small and failing here must not fail the install.
            _ = try? await AssetInventory.reserve(locale: supported)
            progress(1)
        } catch let error as SpeechError {
            throw error
        } catch {
            throw SpeechError.unavailable("Could not download speech assets: \(error.localizedDescription)")
        }
    }

    static func name(of locale: Locale) -> String {
        Locale.current.localizedString(forIdentifier: locale.identifier) ?? locale.identifier
    }
}

/// Foundation.Progress is thread-safe but not Sendable.
private struct ProgressWatcher: Sendable {
    let progress: Progress
    init(_ progress: Progress) { self.progress = progress }
    var fraction: Double { progress.fractionCompleted }
}

// MARK: Permissions

enum SpeechPermission: Equatable, Sendable { case authorized, denied, undetermined }

protocol SpeechPermissions: Sendable {
    func requestMicrophone() async -> Bool
    func requestSpeech() async -> SpeechPermission
}

/// Prompts run here, in the foreground app, at arm time. They cannot be shown later
/// while the user is typing in another app.
struct LiveSpeechPermissions: SpeechPermissions {
    func requestMicrophone() async -> Bool {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: return true
        case .denied: return false
        default: return await AVAudioApplication.requestRecordPermission()
        }
    }

    func requestSpeech() async -> SpeechPermission {
        switch SFSpeechRecognizer.authorizationStatus() {
        case .authorized: return .authorized
        case .denied, .restricted: return .denied
        default:
            let status = await withCheckedContinuation { (cont: CheckedContinuation<SFSpeechRecognizerAuthorizationStatus, Never>) in
                SFSpeechRecognizer.requestAuthorization { cont.resume(returning: $0) }
            }
            return status == .authorized ? .authorized : .denied
        }
    }
}
