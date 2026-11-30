import SwiftUI
import Observation
import AVFoundation
import Speech
import JargonCore

/// What the OS and the speech engine actually report. Nothing here is assumed or simulated.
@MainActor @Observable
final class SetupModel {
    enum Access { case undetermined, granted, denied }

    private(set) var microphone: Access = .undetermined
    private(set) var speechRecognition: Access = .undetermined
    private(set) var transcriber: TranscriberAvailability?
    /// Non-nil only while the engine is installing assets, with the engine's own progress.
    private(set) var installProgress: Double?
    private(set) var installError: String?

    var accessGranted: Bool { microphone == .granted && speechRecognition == .granted }
    var speechReady: Bool { if case .ready = transcriber { true } else { false } }

    func refresh(using session: DictationSession) async {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: microphone = .granted
        case .denied: microphone = .denied
        default: microphone = .undetermined
        }
        switch SFSpeechRecognizer.authorizationStatus() {
        case .authorized: speechRecognition = .granted
        case .denied, .restricted: speechRecognition = .denied
        default: speechRecognition = .undetermined
        }
        transcriber = await session.speech.availability(locale: Locale(identifier: session.settings.localeIdentifier))
    }

    func requestAccess(using session: DictationSession) async {
        if microphone == .undetermined { _ = await Self.requestMicrophone() }
        if speechRecognition == .undetermined {
            _ = await Self.requestSpeechAuthorization()
        }
        await refresh(using: session)
    }

    func installAssets(using session: DictationSession) async {
        guard installProgress == nil else { return }
        installError = nil
        installProgress = 0
        do {
            try await session.speech.installAssets(
                locale: Locale(identifier: session.settings.localeIdentifier),
                progress: Self.progressRelay(to: self))
        } catch {
            installError = Self.message(for: error)
        }
        installProgress = nil
        await refresh(using: session)
    }

    // System callbacks arrive on arbitrary queues. Build them in nonisolated helpers so they never
    // inherit MainActor isolation (Swift 6 would trap with _dispatch_assert_queue_fail).
    private nonisolated static func requestSpeechAuthorization() async -> SFSpeechRecognizerAuthorizationStatus {
        await withCheckedContinuation { continuation in
            SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
        }
    }

    private nonisolated static func requestMicrophone() async -> Bool {
        await AVAudioApplication.requestRecordPermission()
    }

    private nonisolated static func progressRelay(to model: SetupModel) -> @Sendable (Double) -> Void {
        { [weak model] fraction in Task { @MainActor in model?.installProgress = fraction } }
    }

    private static func message(for error: Error) -> String {
        if case SpeechError.unavailable(let reason) = error { return reason }
        return "The download didn't finish. Check your connection and try again."
    }
}
