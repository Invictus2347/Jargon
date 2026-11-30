import Foundation

// MARK: Errors

/// Thrown by the file stores. `errorDescription` is written for the user.
public enum StoreError: Error, Equatable, LocalizedError, Sendable {
    /// The file exists but cannot be read. It is left untouched so nothing is lost.
    case corrupt(file: String)
    case unsupportedVersion(file: String, found: Int)
    case invalidMapping(String)
    /// Another enabled mapping already uses one of these triggers (desktop `MappingError::Collision`).
    case mappingCollision(with: [UUID])
    case tooManyMappings
    case invalidRole(String)
    case tooManyRoles
    case duplicateRole(String)

    public var errorDescription: String? {
        switch self {
        case .corrupt(let file): "Jargon could not read \(file). It was left as it is."
        case .unsupportedVersion(let file, _): "\(file) was saved by a newer version of Jargon."
        case .invalidMapping(let why): why
        case .mappingCollision: "Another mapping already uses one of these trigger phrases."
        case .tooManyMappings: "You can keep up to \(FileMappingStore.maxMappings) mappings."
        case .invalidRole(let why): why
        case .tooManyRoles: "You can keep up to \(RolePreset.maxCustom) custom roles."
        case .duplicateRole(let id): "Two custom roles share the id \(id)."
        }
    }
}

// MARK: Shared file helpers

private enum StoreFile {
    static let schemaVersion = 1

    static func encoder() -> JSONEncoder {
        let e = JSONEncoder()
        e.outputFormatting = [.sortedKeys]
        return e
    }

    /// Atomic replace, then the given file protection (app-private; deliberately not excluded from
    /// backup). Mappings and roles use `.completeUntilFirstUserAuthentication` so a locked, armed
    /// session can read them; history uses `.completeUnlessOpen`. Creates the directory on first write.
    static func write(_ data: Data, to url: URL, protection: FileProtectionType) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: url, options: [.atomic])
        #if os(iOS)
        try FileManager.default.setAttributes([.protectionKey: protection], ofItemAtPath: url.path)
        #endif
    }

    /// nil when the file does not exist yet.
    static func read(_ url: URL) throws -> Data? {
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        return try Data(contentsOf: url)
    }
}

private struct Envelope<Item: Codable>: Codable {
    var schemaVersion: Int
    var items: [Item]
}

private func load<Item: Codable>(_ type: Item.Type, from url: URL) throws -> [Item] {
    guard let data = try StoreFile.read(url) else { return [] }
    guard let envelope = try? JSONDecoder().decode(Envelope<Item>.self, from: data) else {
        throw StoreError.corrupt(file: url.lastPathComponent)
    }
    guard envelope.schemaVersion == StoreFile.schemaVersion else {
        throw StoreError.unsupportedVersion(file: url.lastPathComponent, found: envelope.schemaVersion)
    }
    return envelope.items
}

private func save<Item: Codable>(
    _ items: [Item], to url: URL,
    protection: FileProtectionType = .completeUntilFirstUserAuthentication
) throws {
    let data = try StoreFile.encoder().encode(Envelope(schemaVersion: StoreFile.schemaVersion, items: items))
    try StoreFile.write(data, to: url, protection: protection)
}

// MARK: Settings (App Group)

/// `JargonSettings` as JSON `Data` under `AppGroupSettingsStore.key` in the App Group suite. The
/// keyboard reads exactly that key. Default `JSONEncoder`/`JSONDecoder` strategies.
// UserDefaults is documented thread-safe; the SDK just does not mark it Sendable.
public final class AppGroupSettingsStore: SettingsStore, @unchecked Sendable {
    public static let key = "settings"

    private let defaults: UserDefaults
    /// False when the App Group suite could not be opened (missing entitlement). Settings then live
    /// only in this process's standard defaults, and the keyboard cannot see them.
    public let isShared: Bool

    public init(suiteName: String = FlowIPC.appGroup) {
        if let suite = UserDefaults(suiteName: suiteName) {
            defaults = suite
            isShared = true
        } else {
            defaults = .standard
            isShared = false
        }
    }

    public func load() -> JargonSettings {
        guard let data = defaults.data(forKey: Self.key) else { return JargonSettings() }
        let settings = Self.decode(data)
        // Rewrites consent saved as a plain set once, so the old key does not linger. The keyboard only reads.
        if Self.hasLegacyConsent(data) { save(settings) }
        return settings
    }

    static func hasLegacyConsent(_ data: Data) -> Bool {
        (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["consentedProviders"] != nil
    }

    /// Strict decode, then tolerant. Shared with the keyboard so both read upgrades the same way.
    public static func decode(_ data: Data) -> JargonSettings {
        if let settings = try? JSONDecoder().decode(JargonSettings.self, from: data) { return settings }
        return tolerantDecode(data)
    }

    public func save(_ settings: JargonSettings) {
        guard let data = try? JSONEncoder().encode(settings) else { return }
        defaults.set(data, forKey: Self.key)
    }

    /// Synthesized decoding fails when a key is missing (a newer or older build added a field).
    /// Keep every field that still decodes and use the default for the rest, so an upgrade never
    /// resets consent or provider choices.
    static func tolerantDecode(_ data: Data) -> JargonSettings {
        var s = JargonSettings()
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return s }
        func value<T: Decodable>(_ key: String, _ type: T.Type) -> T? {
            guard let raw = object[key],
                let bytes = try? JSONSerialization.data(withJSONObject: [raw]),
                let boxed = try? JSONDecoder().decode([T].self, from: bytes)
            else { return nil }
            return boxed.first
        }
        s.defaultMode = value("defaultMode", JargonMode.self) ?? s.defaultMode
        s.selectedRoleID = value("selectedRoleID", String.self) ?? s.selectedRoleID
        s.promptProvider = value("promptProvider", ProviderID.self) ?? s.promptProvider
        s.commandProvider = value("commandProvider", ProviderID.self) ?? s.commandProvider
        s.readCursorContext = value("readCursorContext", Bool.self) ?? s.readCursorContext
        s.historyEnabled = value("historyEnabled", Bool.self) ?? s.historyEnabled
        s.armTimeoutMinutes = value("armTimeoutMinutes", Int.self) ?? s.armTimeoutMinutes
        s.localeIdentifier = value("localeIdentifier", String.self) ?? s.localeIdentifier
        if let receipts = value("consentReceipts", [ConsentReceipt].self) {
            s.consentReceipts = receipts
        } else {
            // Builds before receipts saved a plain set. That consent was given to a text that named Prompt and
            // Command only, so the receipt covers exactly those; Auto Prompt asks the first time it would send.
            // The time is fixed so every process (app, keyboard, action extension) decodes the same receipt.
            let legacy = value("consentedProviders", Set<ProviderID>.self) ?? []
            for provider in legacy.sorted(by: { $0.rawValue < $1.rawValue }) {
                s.grantConsent(for: provider, scope: ConsentReceipt.legacyScope, at: .distantPast)
            }
        }
        s.onboardingComplete = value("onboardingComplete", Bool.self) ?? s.onboardingComplete
        s.keyboardHaptics = value("keyboardHaptics", Bool.self) ?? s.keyboardHaptics
        return s
    }
}

// MARK: History

/// `history.json` in `directory`, newest first, capped at `maxEntries`.
public final class FileHistoryStore: HistoryStore, Sendable {
    public static let maxEntries = 1000
    private let url: URL
    private let lock = NSLock()

    public init(directory: URL) { url = directory.appendingPathComponent("history.json") }

    public func list() throws -> [HistoryEntry] {
        lock.lock(); defer { lock.unlock() }
        return try load(HistoryEntry.self, from: url).sorted { $0.createdAt > $1.createdAt }
    }

    public func append(_ entry: HistoryEntry) throws {
        lock.lock(); defer { lock.unlock() }
        var entries = try load(HistoryEntry.self, from: url).filter { $0.id != entry.id }
        entries.append(entry)
        entries.sort { $0.createdAt > $1.createdAt }
        try save(Array(entries.prefix(Self.maxEntries)), to: url, protection: .completeUnlessOpen)
    }

    public func delete(id: UUID) throws {
        lock.lock(); defer { lock.unlock() }
        let entries = try load(HistoryEntry.self, from: url)
        guard entries.contains(where: { $0.id == id }) else { return }
        try save(entries.filter { $0.id != id }, to: url, protection: .completeUnlessOpen)
    }

    public func clear() throws {
        lock.lock(); defer { lock.unlock() }
        try save([HistoryEntry](), to: url, protection: .completeUnlessOpen)
    }
}

// MARK: Mappings

/// `mappings.json` in `directory`, in the order the user created them. `upsert` enforces the
/// desktop authoring rules (`MappingDraft::validate` and the repository collision check).
public final class FileMappingStore: MappingStore, Sendable {
    public static let maxMappings = 2000  // desktop MAX_ENTRIES
    public static let maxAliases = 20
    public static let maxAliasCharacters = 128
    public static let maxCanonicalBytes = 8192
    private let url: URL
    private let lock = NSLock()

    public init(directory: URL) { url = directory.appendingPathComponent("mappings.json") }

    public func list() throws -> [Mapping] {
        lock.lock(); defer { lock.unlock() }
        return try load(Mapping.self, from: url)
    }

    public func upsert(_ mapping: Mapping) throws {
        lock.lock(); defer { lock.unlock() }
        try Self.validate(mapping)
        var all = try load(Mapping.self, from: url)
        let existing = all.firstIndex { $0.id == mapping.id }
        if existing == nil, all.count >= Self.maxMappings { throw StoreError.tooManyMappings }
        if mapping.enabled {
            let clashes = all.filter { $0.id != mapping.id && $0.enabled && Self.collide($0, mapping) }.map(\.id)
            if !clashes.isEmpty { throw StoreError.mappingCollision(with: clashes) }
        }
        if let existing { all[existing] = mapping } else { all.append(mapping) }
        try save(all, to: url)
    }

    public func delete(id: UUID) throws {
        lock.lock(); defer { lock.unlock() }
        let all = try load(Mapping.self, from: url)
        guard all.contains(where: { $0.id == id }) else { return }
        try save(all.filter { $0.id != id }, to: url)
    }

    /// Desktop `MappingDraft::validate` (Phrase), minus fields the iPhone model does not have.
    public static func validate(_ mapping: Mapping) throws {
        if mapping.canonical.isEmpty || mapping.canonical.utf8.count > maxCanonicalBytes {
            throw StoreError.invalidMapping("Write what the phrase should become, up to 8 KB.")
        }
        if mapping.aliases.isEmpty || mapping.aliases.count > maxAliases {
            throw StoreError.invalidMapping("Use 1 to \(maxAliases) trigger phrases.")
        }
        for (i, alias) in mapping.aliases.enumerated() {
            let trimmed = alias.text.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty || alias.text.unicodeScalars.count > maxAliasCharacters || trimmed != alias.text {
                throw StoreError.invalidMapping(
                    "Trigger phrases must be 1 to \(maxAliasCharacters) characters, with no space at either end.")
            }
            if mapping.aliases[..<i].contains(where: { collide($0, alias) }) {
                throw StoreError.invalidMapping("Each trigger phrase in a mapping must be different.")
            }
        }
    }

    /// Desktop `aliases_collide`: equal after normalization; case-sensitive only if both are.
    private static func collide(_ a: MappingAlias, _ b: MappingAlias) -> Bool {
        let sensitive = a.caseSensitive && b.caseSensitive
        return PhraseMappingEngine.normalize(a.text, caseSensitive: sensitive).text
            == PhraseMappingEngine.normalize(b.text, caseSensitive: sensitive).text
    }

    private static func collide(_ a: Mapping, _ b: Mapping) -> Bool {
        a.aliases.contains { x in b.aliases.contains { collide(x, $0) } }
    }
}

// MARK: Roles

/// `custom-roles.json` in `directory`. Built-ins come from `BuiltInRoles`; limits are desktop's.
public final class FileRoleStore: RoleStore, Sendable {
    private let url: URL
    private let lock = NSLock()

    public init(directory: URL) { url = directory.appendingPathComponent("custom-roles.json") }

    public func builtIns() -> [RolePreset] { BuiltInRoles.all }

    public func custom() throws -> [RolePreset] {
        lock.lock(); defer { lock.unlock() }
        return try load(RolePreset.self, from: url)
    }

    public func saveCustom(_ roles: [RolePreset]) throws {
        lock.lock(); defer { lock.unlock() }
        if roles.count > RolePreset.maxCustom { throw StoreError.tooManyRoles }
        var ids = Set<String>()
        for role in roles {
            if let problem = RoleRules.problem(for: role) { throw StoreError.invalidRole(problem) }
            if !ids.insert(role.id).inserted { throw StoreError.duplicateRole(role.id) }
        }
        try save(roles, to: url)
    }

    public func role(id: String) -> RolePreset? {
        if let built = BuiltInRoles.role(id: id) { return built }
        return (try? custom())?.first { $0.id == id }
    }
}
