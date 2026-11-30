import Foundation

/// Keyboard <-> app IPC contract. The keyboard cannot record, so it sends commands to the armed app and the
/// app publishes state back; both travel as files in the App Group with a Darwin notification.
public enum FlowIPC {
    public static let schemaVersion = 1
    /// The App Group id every process shares. Build settings define it once (`JARGON_APP_GROUP`) and each target's
    /// Info.plist carries it as `JargonAppGroup`, so entitlements and code cannot disagree. The literal is the
    /// default for contexts with no Info.plist entry, such as the package's own tests.
    public static let appGroup = Bundle.main.object(forInfoDictionaryKey: "JargonAppGroup") as? String ?? defaultAppGroup
    static let defaultAppGroup = "group.com.jargon.ios"
    public static let urlScheme = "jargon"
    public static let commandNotification = "com.jargon.ios.flow.command"
    public static let stateNotification = "com.jargon.ios.flow.state"
    public static let stateFile = "flow/state.json"
    public static let commandFile = "flow/command.json"
    public static let defaultArmTimeoutMinutes = 5

    /// The shared App Group container, or nil when the build lacks the App Group entitlement.
    public static func containerURL() -> URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup)
    }

    public static func url(_ route: FlowRoute) -> URL {
        switch route {
        case .arm: URL(string: "jargon://flow/arm")!
        case .end: URL(string: "jargon://flow/end")!
        case .start(let mode): URL(string: "jargon://flow/start?mode=\(mode.rawValue)")!
        }
    }
}

public enum FlowRoute: Equatable, Sendable {
    case arm
    case start(JargonMode)
    case end

    /// Parses `jargon://flow/...`; nil for anything else.
    public init?(url: URL) {
        guard url.scheme == FlowIPC.urlScheme, url.host == "flow" else { return nil }
        switch url.path {
        case "/arm": self = .arm
        case "/end": self = .end
        case "/start":
            let raw = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first { $0.name == "mode" }?.value
            self = .start(raw.flatMap(JargonMode.init(rawValue:)) ?? .plain)
        default: return nil
        }
    }
}

public enum FlowPhase: String, Codable, Sendable {
    /// No audio session. Keyboard must hand off to the app to arm.
    case idle
    /// Audio session live, discarding buffers, ready for a start command.
    case armed
    case recording
    case transcribing
    case composing
    /// `result` holds text for the generation that produced it.
    case ready
    case failed
}

public struct CursorContext: Codable, Equatable, Sendable {
    public static let maxBefore = 4000, maxSelected = 4000, maxAfter = 2000
    public var before: String
    public var selected: String?
    public var after: String

    /// Truncates to the context caps, keeping the text nearest the cursor.
    public init(before: String, selected: String?, after: String) {
        self.before = String(before.suffix(Self.maxBefore))
        self.selected = selected.map { String($0.prefix(Self.maxSelected)) }
        self.after = String(after.prefix(Self.maxAfter))
    }
}

public struct FlowResult: Codable, Equatable, Sendable, Identifiable {
    public var id: UUID
    public var generation: UInt64
    public var mode: JargonMode
    /// Transcript after mappings; immutable Original.
    public var original: String
    /// Text to insert. Equals `original` in Plain or on labelled fallback.
    public var text: String
    /// Non-nil when the rewrite failed and `text` fell back to `original`.
    public var fallbackReason: String?
    public var createdAt: Date

    public init(
        id: UUID = UUID(), generation: UInt64, mode: JargonMode, original: String,
        text: String, fallbackReason: String? = nil, createdAt: Date = .now
    ) {
        self.id = id; self.generation = generation; self.mode = mode; self.original = original
        self.text = text; self.fallbackReason = fallbackReason; self.createdAt = createdAt
    }
}

public struct FlowState: Codable, Equatable, Sendable {
    public var schema: Int = FlowIPC.schemaVersion
    public var phase: FlowPhase = .idle
    public var generation: UInt64 = 0
    public var revision: UInt64 = 0
    public var mode: JargonMode = .plain
    /// The keyboard `.start` or `.autoPrompt` most recently accepted; lets the keyboard learn its generation.
    public var lastCommandID: UUID?
    public var armedUntil: Date?
    /// 0...1 input meter while recording.
    public var level: Float = 0
    public var partialText: String?
    public var result: FlowResult?
    /// User-facing reason when phase == .failed or a command was refused.
    public var fault: String?
    /// Id of the keyboard command that `fault` refers to when a command was refused (not run).
    public var refusedCommandID: UUID?
    /// When the app last received any keyboard command (setup "keyboard connected" check).
    public var keyboardLastSeenAt: Date?
    /// App heartbeat; keyboard treats armed state older than 10 s as stale (app suspended/killed).
    public var heartbeat: Date = .now

    public init() {}
    public var isArmed: Bool { phase != .idle }
}

/// `autoPrompt` (Auto Prompt): rewrite `FlowCommand.selection` into a prompt with the Prompt
/// pipeline, no recording. Accepted like a start (new generation, `lastCommandID`), so the keyboard's insert
/// guard applies unchanged. A failed Auto Prompt is `.failed` with no result: nothing is inserted.
/// Adding a kind is additive; an older app rejects the command file as a version mismatch.
public enum FlowCommandKind: String, Codable, Sendable { case start, stop, cancel, consumed, end, autoPrompt }

public struct FlowCommand: Codable, Equatable, Sendable, Identifiable {
    public var schema: Int = FlowIPC.schemaVersion
    public var id: UUID
    public var kind: FlowCommandKind
    public var mode: JargonMode?
    /// Present only when the cursor-context consent is on and mode == .command.
    public var context: CursorContext?
    /// For `.consumed`.
    public var resultID: UUID?
    public var issuedAt: Date
    /// For `.autoPrompt`: the selected text, at most `AutoPromptInput.maxCharacters`. Sent only on the
    /// user's tap of Auto Prompt; the app deletes the command file as soon as it has read it.
    public var selection: String?

    public init(
        id: UUID = UUID(), kind: FlowCommandKind, mode: JargonMode? = nil,
        context: CursorContext? = nil, resultID: UUID? = nil, issuedAt: Date = .now,
        selection: String? = nil
    ) {
        self.id = id; self.kind = kind; self.mode = mode; self.context = context
        self.resultID = resultID; self.issuedAt = issuedAt; self.selection = selection
    }
}
