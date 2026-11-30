import AppIntents

/// Makes the intents appear in the Shortcuts app and Siri, and in the Action Button picker.
struct JargonShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: StartDictationIntent(),
            phrases: ["Start dictation with \(.applicationName)", "Dictate with \(.applicationName)"],
            shortTitle: "Start dictation", systemImageName: "waveform")
        AppShortcut(
            intent: EndSessionIntent(),
            phrases: ["End my \(.applicationName) session"],
            shortTitle: "End session", systemImageName: "mic.slash")
    }
}
