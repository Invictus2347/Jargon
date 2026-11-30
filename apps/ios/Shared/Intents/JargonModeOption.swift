import AppIntents
import JargonCore

/// The mode parameter for App Intents. Lives in Shared/ because the app and the widget extension both compile
/// the intents. `JargonMode` itself stays a plain Codable type in JargonCore.
enum JargonModeOption: String, AppEnum {
    case plain, prompt, command

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Jargon mode"
    static let caseDisplayRepresentations: [JargonModeOption: DisplayRepresentation] = [
        .plain: DisplayRepresentation(title: "Plain", subtitle: "Your words with your mappings. Never leaves the iPhone."),
        .prompt: DisplayRepresentation(title: "Prompt", subtitle: "Rewrites what you say into a prompt."),
        .command: DisplayRepresentation(title: "Command", subtitle: "Acts on the text around the cursor.")
    ]

    var mode: JargonMode {
        switch self {
        case .plain: .plain
        case .prompt: .prompt
        case .command: .command
        }
    }
}
