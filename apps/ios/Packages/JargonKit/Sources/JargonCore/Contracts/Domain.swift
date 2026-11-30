import Foundation

// Domain contracts shared by the app, keyboard and extensions.

public enum JargonMode: String, Codable, CaseIterable, Sendable, Identifiable {
    case plain, prompt, command
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .plain: "Plain";
        case .prompt: "Prompt";
        case .command: "Command"
        }
    }
    /// Plain never calls a provider.
    public var usesProvider: Bool { self != .plain }
}

// MARK: Mappings (desktop parity: crates/jargon-mappings, Phrase kind)

public struct MappingAlias: Codable, Equatable, Hashable, Sendable {
    public var text: String
    public var caseSensitive: Bool
    public init(text: String, caseSensitive: Bool = false) { self.text = text; self.caseSensitive = caseSensitive }
}

public struct Mapping: Codable, Equatable, Identifiable, Sendable {
    public var id: UUID
    /// What appears in the output.
    public var canonical: String
    /// What the user may say/what recognition may produce.
    public var aliases: [MappingAlias]
    /// Revoked mappings are kept for history but never applied.
    public var enabled: Bool
    public var note: String?
    public var updatedAt: Date
    public init(
        id: UUID = UUID(), canonical: String, aliases: [MappingAlias], enabled: Bool = true,
        note: String? = nil, updatedAt: Date = .now
    ) {
        self.id = id; self.canonical = canonical; self.aliases = aliases; self.enabled = enabled
        self.note = note; self.updatedAt = updatedAt
    }
}

public struct MappingApplication: Equatable, Sendable {
    public var mappingID: UUID
    /// UTF-16 range in the *output* string.
    public var outputRange: Range<Int>
    public var matchedText: String
}

public struct MappingOutcome: Equatable, Sendable {
    public var text: String
    public var applied: [MappingApplication]
    public init(text: String, applied: [MappingApplication]) { self.text = text; self.applied = applied }
}

public protocol MappingEngine: Sendable {
    /// Deterministic. Same inputs, same output. Never touches protected spans (URLs, code, emails).
    func apply(to text: String, mappings: [Mapping]) -> MappingOutcome
    /// Recognition bias terms (canonicals first), deduplicated, capped at `limit`.
    func vocabulary(from mappings: [Mapping], limit: Int) -> [String]
}

// MARK: Roles (desktop parity: apps/desktop/src/roles.ts, style_profiles.rs)

public struct RolePreset: Codable, Equatable, Identifiable, Hashable, Sendable {
    public static let maxCustom = 24, nameLimit = 60, promptLimit = 2000
    /// Built-in ids match desktop `Perspective` raw values (auto, software_engineer, ...); custom ids are "custom:<uuid>".
    public var id: String
    public var name: String
    /// System prompt used in Prompt mode.
    public var systemPrompt: String
    public var isBuiltIn: Bool
    public init(id: String, name: String, systemPrompt: String, isBuiltIn: Bool) {
        self.id = id; self.name = name; self.systemPrompt = systemPrompt; self.isBuiltIn = isBuiltIn
    }
}

// MARK: Providers and composition

public enum ProviderID: String, Codable, CaseIterable, Sendable, Identifiable {
    case appleOnDevice, openAI, anthropic
    public var id: String { rawValue }
    public var isRemote: Bool { self != .appleOnDevice }
    public var title: String {
        switch self {
        case .appleOnDevice: "Apple on-device";
        case .openAI: "OpenAI";
        case .anthropic: "Anthropic"
        }
    }
}

public struct ProviderStatus: Equatable, Sendable {
    public var id: ProviderID
    public var available: Bool
    /// Why it cannot run now, in the user's words ("Add an API key", "Apple Intelligence is off").
    public var unavailableReason: String?
    public var hasKey: Bool
    public var consented: Bool
    public init(id: ProviderID, available: Bool, unavailableReason: String?, hasKey: Bool, consented: Bool) {
        self.id = id; self.available = available; self.unavailableReason = unavailableReason
        self.hasKey = hasKey; self.consented = consented
    }
}

public struct ComposeRequest: Equatable, Sendable {
    public var mode: JargonMode  // .prompt or .command
    public var original: String  // mapped transcript (Prompt: what to rewrite; Command: the instruction)
    public var role: RolePreset?  // Prompt mode
    public var context: CursorContext?  // Command mode, consent-gated
    /// The kind of the user's text this request sends. A remote provider is used only if consent covers it.
    public var dataClass: ConsentDataClass
    /// `dataClass` defaults to what `mode` sends; Auto Prompt passes `.selectedText`.
    public init(
        mode: JargonMode, original: String, role: RolePreset?, context: CursorContext?,
        dataClass: ConsentDataClass? = nil
    ) {
        self.mode = mode; self.original = original; self.role = role; self.context = context
        self.dataClass = dataClass ?? ConsentDataClass(for: mode)
    }
}

public struct ComposeResult: Equatable, Sendable {
    public var text: String
    public var provider: ProviderID
    public init(text: String, provider: ProviderID) { self.text = text; self.provider = provider }
}

public enum ComposeError: Error, Equatable, Sendable {
    case providerUnavailable(String)
    case consentRequired(ProviderID)
    case missingKey(ProviderID)
    case remote(status: Int?, message: String)
    case emptyResult
    case cancelled
}

public protocol Composer: Sendable {
    func status(of provider: ProviderID) async -> ProviderStatus
    /// Throws; caller (session) falls back to `request.original` and labels it.
    func compose(_ request: ComposeRequest, using provider: ProviderID) async throws -> ComposeResult
}

// MARK: Speech

public enum TranscriberEngine: String, Codable, Sendable { case speechAnalyzer, sfSpeechOnDevice }

public enum TranscriberAvailability: Equatable, Sendable {
    case ready(TranscriberEngine)
    /// On-device assets must be downloaded first; `install()` does it.
    case needsAssets(TranscriberEngine)
    case unavailable(String)
}

public struct Transcript: Equatable, Sendable {
    public var text: String
    public var engine: TranscriberEngine
    public var duration: TimeInterval
    public init(text: String, engine: TranscriberEngine, duration: TimeInterval) {
        self.text = text; self.engine = engine; self.duration = duration
    }
}

public enum SpeechError: Error, Equatable, Sendable {
    case microphoneDenied, speechDenied, notArmed, alreadyRecording, notRecording
    case unavailable(String)
    case audioSession(String)
    case recognition(String)
    case nothingHeard
}

/// Owns the microphone. `arm` keeps the background audio session alive (buffers discarded);
/// utterances are recorded only between `begin` and `finish`.
@MainActor
public protocol SpeechEngine: AnyObject {
    var isArmed: Bool { get }
    func availability(locale: Locale) async -> TranscriberAvailability
    func installAssets(locale: Locale, progress: @escaping @Sendable (Double) -> Void) async throws
    func arm() async throws
    func disarm()
    func begin(
        locale: Locale, vocabulary: [String],
        onPartial: @escaping @Sendable (String) -> Void,
        onLevel: @escaping @Sendable (Float) -> Void) async throws
    func finish() async throws -> Transcript
    func cancel()
}

// MARK: Settings and history

public struct JargonSettings: Codable, Equatable, Sendable {
    public var defaultMode: JargonMode = .plain
    public var selectedRoleID: String = "auto"
    public var promptProvider: ProviderID = .appleOnDevice
    public var commandProvider: ProviderID = .appleOnDevice
    /// Consent for the keyboard to send text around the cursor.
    public var readCursorContext: Bool = false
    public var historyEnabled: Bool = false
    public var armTimeoutMinutes: Int = FlowIPC.defaultArmTimeoutMinutes
    public var localeIdentifier: String = Locale.current.identifier
    /// The user's permission for each remote provider. Read through `hasConsent(for:)`.
    public var consentReceipts: [ConsentReceipt] = []
    public var onboardingComplete: Bool = false
    public var keyboardHaptics: Bool = true
    public init() {}
}

/// Persists in the App Group so the keyboard can read it. Keyboard never writes it.
public protocol SettingsStore: AnyObject, Sendable {
    func load() -> JargonSettings
    func save(_ settings: JargonSettings)
}

public struct HistoryEntry: Codable, Equatable, Identifiable, Sendable {
    public var id: UUID
    public var mode: JargonMode
    public var original: String
    public var text: String
    public var provider: ProviderID?
    public var fallbackReason: String?
    public var createdAt: Date
    /// nil on entries saved before Auto Prompt existed (they are all speech).
    public var source: TextSource?
    public init(
        id: UUID = UUID(), mode: JargonMode, original: String, text: String,
        provider: ProviderID?, fallbackReason: String?, createdAt: Date = .now, source: TextSource? = nil
    ) {
        self.id = id; self.mode = mode; self.original = original; self.text = text
        self.provider = provider; self.fallbackReason = fallbackReason; self.createdAt = createdAt
        self.source = source
    }
}

/// App-private, file protection `.completeUnlessOpen`. Only written when `historyEnabled`.
public protocol HistoryStore: AnyObject, Sendable {
    func list() throws -> [HistoryEntry]
    func append(_ entry: HistoryEntry) throws
    func delete(id: UUID) throws
    func clear() throws
}

/// App-private mapping library (also exported read-only to the App Group as vocabulary for nothing else).
public protocol MappingStore: AnyObject, Sendable {
    func list() throws -> [Mapping]
    func upsert(_ mapping: Mapping) throws
    func delete(id: UUID) throws
}

public protocol RoleStore: AnyObject, Sendable {
    func builtIns() -> [RolePreset]
    func custom() throws -> [RolePreset]
    func saveCustom(_ roles: [RolePreset]) throws
    func role(id: String) -> RolePreset?
}
