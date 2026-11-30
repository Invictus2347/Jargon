import Foundation
import Security
import Synchronization
import JargonCore

public enum KeychainError: Error, Equatable, Sendable {
    /// The key was empty or contained characters that cannot be sent as an HTTP header value.
    case invalidKey
    /// `OSStatus` from Security; never carries the key.
    case osStatus(Int32)
}

extension KeychainError {
    private static let saveFailed = "Couldn't save the key to the Keychain. Try again."

    /// What to tell the user when a key could not be saved.
    public var message: String {
        switch self {
        case .invalidKey:
            "That isn't a usable API key. A key is a single line of up to \(KeychainStore.maxKeyBytes) plain letters, numbers and symbols, with no spaces or accented characters. Copy it again from your provider's dashboard."
        case .osStatus:
            Self.saveFailed
        }
    }

    /// `message` for whatever a save threw; anything that is not a `KeychainError` reads as a failed save.
    public static func message(for error: any Error) -> String {
        (error as? KeychainError)?.message ?? saveFailed
    }
}

/// Storage seam so tests can run without a keychain entitlement (macOS test host).
public protocol KeychainBackend: Sendable {
    func read(service: String, account: String) -> String?
    func write(_ value: String, service: String, account: String) throws
    func delete(service: String, account: String) throws
    /// Moves an item saved before the shared access group existed into it. Idempotent; a no-op by default.
    func migrateLegacy(service: String, account: String)
}

extension KeychainBackend {
    public func migrateLegacy(service: String, account: String) {}
}

/// Generic-password items. `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, no iCloud sync
/// (`kSecAttrSynchronizable` false). Keys are never logged and never returned in an error.
///
/// Access group (Auto Prompt): the app and the Auto Prompt action extension share
/// `<team>.com.jargon.ios.shared` so Share > Auto Prompt can use the configured remote Prompt provider.
/// The keyboard does NOT have that entitlement and never reads keys; its Auto Prompt runs in the app.
public final class KeychainStore: Sendable {
    /// Info.plist key holding `$(AppIdentifierPrefix)com.jargon.ios.shared` (app and action extension only).
    public static let accessGroupInfoKey = "JargonKeychainAccessGroup"

    /// Longest key accepted. Keys become HTTP header values.
    public static let maxKeyBytes = 512

    private let service: String
    private let backend: any KeychainBackend
    private let migrated = Mutex(false)

    public init(service: String = "com.jargon.ios.providers", accessGroup: String? = nil) {
        self.service = service
        self.backend = SecItemKeychainBackend(accessGroup: accessGroup)
    }

    /// The shared access group from the bundle's Info.plist, or nil when the build was not signed with a team
    /// (the prefix did not expand), in which case the store uses the default group.
    public static func sharedAccessGroup(in bundle: Bundle = .main) -> String? {
        guard let raw = bundle.object(forInfoDictionaryKey: accessGroupInfoKey) as? String else { return nil }
        return isTeamPrefixed(raw) ? raw : nil
    }

    static func isTeamPrefixed(_ group: String) -> Bool {
        let parts = group.split(separator: ".", maxSplits: 1)
        guard parts.count == 2, parts[0].count == 10 else { return false }
        return parts[0].allSatisfy { $0.isASCII && ($0.isUppercase || $0.isNumber) } && !group.contains("$(")
    }

    /// Moves keys saved before the shared group existed (the app's default group) into it, once, before the
    /// first read or write. Under the lock, so no call can see or change a key while it moves. Without this,
    /// Share > Auto Prompt would report "needs an API key" for a key the user already added.
    private func migrateOnce() {
        migrated.withLock { done in
            guard !done else { return }
            for provider in ProviderID.allCases where provider.isRemote {
                backend.migrateLegacy(service: service, account: provider.rawValue)
            }
            done = true
        }
    }

    public init(service: String = "com.jargon.ios.providers", backend: any KeychainBackend) {
        self.service = service
        self.backend = backend
    }

    public func key(for provider: ProviderID) -> String? {
        migrateOnce()
        guard let value = backend.read(service: service, account: provider.rawValue) else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    public func setKey(_ key: String, for provider: ProviderID) throws {
        migrateOnce()
        let trimmed = key.trimmingCharacters(in: .whitespacesAndNewlines)
        // A key becomes an HTTP header value: printable ASCII without spaces only (blocks header injection).
        guard !trimmed.isEmpty, trimmed.utf8.count <= Self.maxKeyBytes,
            trimmed.unicodeScalars.allSatisfy({ $0.value > 0x20 && $0.value < 0x7F })
        else {
            throw KeychainError.invalidKey
        }
        try backend.write(trimmed, service: service, account: provider.rawValue)
    }

    public func removeKey(for provider: ProviderID) throws {
        migrateOnce()
        try backend.delete(service: service, account: provider.rawValue)
    }

    // The Keychain can block (first access after a restart, a busy securityd), so UI code uses these. They run
    // on the global executor, never on the caller's actor.

    @concurrent public func hasKey(for provider: ProviderID) async -> Bool { key(for: provider) != nil }

    @concurrent public func saveKey(_ key: String, for provider: ProviderID) async throws { try setKey(key, for: provider) }

    @concurrent public func deleteKey(for provider: ProviderID) async throws { try removeKey(for: provider) }
}

struct SecItemKeychainBackend: KeychainBackend {
    var accessGroup: String?

    private func base(service: String, account: String, group: String?) -> [CFString: Any] {
        var query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: account,
            kSecAttrSynchronizable: kCFBooleanFalse as Any
        ]
        if let group { query[kSecAttrAccessGroup] = group }
        #if os(macOS)
        query[kSecUseDataProtectionKeychain] = true
        #endif
        return query
    }

    private func base(service: String, account: String) -> [CFString: Any] {
        base(service: service, account: account, group: usableGroup)
    }

    /// The configured group, unless this process lacks the entitlement for it (then the default group, so
    /// an unsigned or mis-provisioned build degrades to the pre-sharing behavior instead of losing keys).
    /// Entitlements cannot change while a process runs, so the probe runs once per group per process.
    private var usableGroup: String? {
        guard let accessGroup else { return nil }
        let ok = Self.entitled(accessGroup) { group in
            var probe = base(service: "com.jargon.ios.entitlement-probe", account: "probe", group: group)
            probe[kSecMatchLimit] = kSecMatchLimitOne
            return SecItemCopyMatching(probe as CFDictionary, nil) != errSecMissingEntitlement
        }
        return ok ? accessGroup : nil
    }

    private struct ProbeCache {
        var results: [String: Bool] = [:]
        var runs = 0
    }
    private static let probeCache = Mutex(ProbeCache())

    /// How many probes actually ran (tests).
    static var probeCount: Int { probeCache.withLock { $0.runs } }

    /// Cached `probe(group)`. The probe runs under the lock, so concurrent first calls run it once.
    static func entitled(_ group: String, probe: (String) -> Bool) -> Bool {
        probeCache.withLock { cache in
            if let known = cache.results[group] { return known }
            cache.runs += 1
            let result = probe(group)
            cache.results[group] = result
            return result
        }
    }

    func read(service: String, account: String) -> String? {
        var query = base(service: service, account: account)
        query[kSecReturnData] = true
        query[kSecMatchLimit] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess,
            let data = out as? Data
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    /// Copies an item that lives outside the shared group into it, then deletes the old copy by its own group.
    func migrateLegacy(service: String, account: String) {
        guard let group = usableGroup else { return }
        var any = base(service: service, account: account, group: nil)
        any[kSecReturnAttributes] = true
        any[kSecMatchLimit] = kSecMatchLimitAll
        var out: CFTypeRef?
        guard SecItemCopyMatching(any as CFDictionary, &out) == errSecSuccess,
            let items = out as? [[CFString: Any]]
        else { return }
        let groups = items.compactMap { $0[kSecAttrAccessGroup] as? String }
        let legacyGroups = groups.filter { $0 != group }
        guard !legacyGroups.isEmpty else { return }
        if !groups.contains(group) {
            var one = base(service: service, account: account, group: legacyGroups[0])
            one[kSecReturnData] = true
            one[kSecMatchLimit] = kSecMatchLimitOne
            var data: CFTypeRef?
            guard SecItemCopyMatching(one as CFDictionary, &data) == errSecSuccess,
                let bytes = data as? Data, let value = String(data: bytes, encoding: .utf8),
                (try? write(value, service: service, account: account)) != nil
            else { return }
        }
        for oldGroup in legacyGroups {
            SecItemDelete(base(service: service, account: account, group: oldGroup) as CFDictionary)
        }
    }

    func write(_ value: String, service: String, account: String) throws {
        let data = Data(value.utf8)
        let query = base(service: service, account: account)
        let update: [CFString: Any] = [
            kSecValueData: data,
            kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        ]
        var status = SecItemUpdate(query as CFDictionary, update as CFDictionary)
        if status == errSecItemNotFound {
            var add = query
            add[kSecValueData] = data
            add[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            status = SecItemAdd(add as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw KeychainError.osStatus(status) }
    }

    /// No group in the query: removing a key removes every copy this process can reach, legacy ones included.
    func delete(service: String, account: String) throws {
        let status = SecItemDelete(base(service: service, account: account, group: nil) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw KeychainError.osStatus(status) }
    }
}
