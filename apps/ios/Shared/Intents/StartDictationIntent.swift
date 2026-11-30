import AppIntents
import JargonCore

/// Action Button / Shortcuts / Control Center trigger. Opens Jargon, arms the session and starts listening in
/// the chosen mode. With no keyboard involved the result stays in the app with Copy.
struct StartDictationIntent: AppIntent {
    static let title: LocalizedStringResource = "Start Jargon dictation"
    static let description = IntentDescription("Opens Jargon and starts listening in the mode you choose.")
    /// iOS 26 replacement for `openAppWhenRun`: bring the app to the foreground before `perform` runs.
    static let supportedModes: IntentModes = .foreground(.immediate)

    @Parameter(title: "Mode", description: "Leave empty to use your default mode.")
    var mode: JargonModeOption?

    static var parameterSummary: some ParameterSummary {
        Summary("Start \(\.$mode) dictation")
    }

    init() {}
    init(mode: JargonModeOption?) { self.mode = mode }

    @MainActor
    func perform() async throws -> some IntentResult {
        let resolved = mode?.mode ?? AppGroupSettingsStore().load().defaultMode
        IntentRouter.shared.submit(.start(resolved))
        return .result()
    }
}
