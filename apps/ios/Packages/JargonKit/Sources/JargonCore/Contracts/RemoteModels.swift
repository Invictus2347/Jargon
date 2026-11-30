/// The one model Jargon asks each remote provider for. Change a model here only: consent is recorded against
/// it, so a new id asks the user again.
public enum RemoteModels {
    public static let openAI = "gpt-6-luna"
    public static let anthropic = "claude-haiku-5-5"
}

extension ProviderID {
    /// The model requested from this provider. nil for the on-device provider, which sends nothing anywhere.
    public var model: String? {
        switch self {
        case .appleOnDevice: nil
        case .openAI: RemoteModels.openAI
        case .anthropic: RemoteModels.anthropic
        }
    }
}
