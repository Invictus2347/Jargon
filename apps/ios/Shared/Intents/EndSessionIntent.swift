import AppIntents
import JargonCore

/// Ends the armed session and turns the microphone off. Does not open the app.
struct EndSessionIntent: AppIntent {
    static let title: LocalizedStringResource = "End Jargon session"
    static let description = IntentDescription("Stops Jargon listening and turns the microphone off.")
    static let supportedModes: IntentModes = .background

    init() {}

    @MainActor
    func perform() async throws -> some IntentResult & ProvidesDialog {
        // Same process as the session (the app was running): deliver directly.
        if IntentRouter.shared.hasHandler {
            IntentRouter.shared.submit(.end)
            return .result(dialog: "Jargon session ended.")
        }
        // Otherwise ask the running app over the same channel the keyboard uses, but only if there is one.
        let channel = try FlowChannel()
        guard let state = try channel.readState(), state.phase != .idle,
            Date().timeIntervalSince(state.heartbeat) < 10
        else {
            return .result(dialog: "No Jargon session is running.")
        }
        try channel.send(FlowCommand(kind: .end))
        return .result(dialog: "Asked Jargon to end the session.")
    }
}
