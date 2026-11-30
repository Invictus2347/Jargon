import SwiftUI
import Observation
import JargonCore

/// Provider readiness as the composer reports it. Nothing is assumed: a provider is "Ready" only when it says so.
@MainActor @Observable
final class ProviderStatusModel {
    private(set) var status: [ProviderID: ProviderStatus] = [:]

    func refresh(using session: DictationSession) async {
        var next: [ProviderID: ProviderStatus] = [:]
        for provider in ProviderID.allCases { next[provider] = await session.composer.status(of: provider) }
        status = next
    }
}

/// The model each remote key last passed "Test key" with. Kept across launches so a key that worked still
/// reads "Key works"; cleared when the key is replaced or removed, and ignored once the model Jargon asks
/// for changes. Never automatic: only an explicit test marks a key.
@MainActor @Observable
final class KeyVerification {
    static let shared = KeyVerification()
    private static let defaultsKey = "keyVerification"

    private let defaults: UserDefaults
    private var passed: [String: String]

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        passed = defaults.dictionary(forKey: Self.defaultsKey) as? [String: String] ?? [:]
    }

    func markWorks(_ id: ProviderID) {
        guard let model = id.model else { return }
        passed[id.rawValue] = model
        defaults.set(passed, forKey: Self.defaultsKey)
    }

    func reset(_ id: ProviderID) {
        passed[id.rawValue] = nil
        defaults.set(passed, forKey: Self.defaultsKey)
    }

    func isVerified(_ id: ProviderID) -> Bool {
        guard let model = id.model else { return false }
        return passed[id.rawValue] == model
    }
}

extension ProviderStatus {
    /// On-device is ready when it says so. A remote key is ready only after the user tested it this run.
    @MainActor var isReady: Bool { id.isRemote ? (available && hasKey && consented && KeyVerification.shared.isVerified(id)) : available }

    /// Short label in the user's words.
    @MainActor var summary: String {
        if id.isRemote {
            if !hasKey { return "Add a key" }
            if !consented { return "Needs your OK" }
            if KeyVerification.shared.isVerified(id) { return "Key works" }
            return available ? "Key saved · not tested yet" : (unavailableReason ?? "Unavailable")
        }
        if available { return "Ready" }
        return unavailableReason ?? "Unavailable"
    }
}
