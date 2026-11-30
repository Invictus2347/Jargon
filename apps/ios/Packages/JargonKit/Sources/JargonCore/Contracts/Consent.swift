import Foundation

/// A kind of the user's text that may leave the device for a remote provider.
public enum ConsentDataClass: String, Codable, CaseIterable, Sendable {
    /// Prompt mode: what was dictated, after mappings, and the chosen role's instructions.
    case dictatedText
    /// Command mode: the spoken instruction. Text around the cursor has its own setting.
    case commandInstruction
    /// Auto Prompt from the keyboard, the Share sheet and inside Jargon: the text the user selected.
    case selectedText

    /// The kind of text a request in `mode` sends.
    public init(for mode: JargonMode) {
        self = mode == .command ? .commandInstruction : .dictatedText
    }

    fileprivate func disclosure(provider: String) -> String {
        switch self {
        case .dictatedText:
            "Prompt mode sends what you said (after your mappings) and the chosen role's instructions to \(provider)."
        case .commandInstruction:
            "Command mode sends your spoken instruction to \(provider), plus the text around your cursor only if you turned that on in Privacy."
        case .selectedText:
            "Auto Prompt, from the keyboard, the Share sheet and inside Jargon, sends the text you select to \(provider)."
        }
    }
}

/// The user's standing permission for one provider, model and set of data classes.
/// It covers a request only while the provider, the model and the kind of text still match what Jargon would
/// send, so a new model or a new kind of text asks again instead of inheriting an older "yes".
public struct ConsentReceipt: Codable, Equatable, Sendable {
    /// Everything Jargon can send today. A fresh grant covers all of it.
    public static let currentScope = Set(ConsentDataClass.allCases)
    /// What the permission text said before Auto Prompt existed. Consent saved by those builds covers only this.
    public static let legacyScope: Set<ConsentDataClass> = [.dictatedText, .commandInstruction]

    public var provider: ProviderID
    public var model: String
    public var scope: Set<ConsentDataClass>
    public var grantedAt: Date

    public init(
        provider: ProviderID, model: String, scope: Set<ConsentDataClass> = ConsentReceipt.currentScope,
        grantedAt: Date = .now
    ) {
        self.provider = provider; self.model = model; self.scope = scope; self.grantedAt = grantedAt
    }

    /// What the user is told before agreeing to `scope`: one sentence per kind of text, in a fixed order.
    public static func disclosure(for provider: ProviderID, scope: Set<ConsentDataClass> = currentScope) -> String {
        let model = provider.model.map { "Jargon asks \(provider.title) for \($0). " } ?? ""
        let sent = ConsentDataClass.allCases.filter(scope.contains).map { $0.disclosure(provider: provider.title) }.joined(separator: " ")
        return model + sent + " Audio is never sent, and Plain mode never contacts a provider. Turn this off any time."
    }
}

extension JargonSettings {
    /// True when the user's permission for `provider` is current for this kind of text: same model, and the
    /// receipt names `dataClass`. Always false for the on-device provider, which needs none.
    public func hasConsent(for provider: ProviderID, covering dataClass: ConsentDataClass) -> Bool {
        guard let model = provider.model,
            let receipt = consentReceipts.first(where: { $0.provider == provider })
        else { return false }
        return receipt.model == model && receipt.scope.contains(dataClass)
    }

    /// True when the permission covers every kind of text Jargon sends today.
    public func hasConsent(for provider: ProviderID) -> Bool {
        ConsentReceipt.currentScope.allSatisfy { hasConsent(for: provider, covering: $0) }
    }

    /// Replaces any earlier receipt for the provider with one for today's model and scope.
    public mutating func grantConsent(
        for provider: ProviderID, scope: Set<ConsentDataClass> = ConsentReceipt.currentScope,
        at date: Date = .now
    ) {
        guard let model = provider.model else { return }
        revokeConsent(for: provider)
        consentReceipts.append(ConsentReceipt(provider: provider, model: model, scope: scope, grantedAt: date))
    }

    public mutating func revokeConsent(for provider: ProviderID) {
        consentReceipts.removeAll { $0.provider == provider }
    }
}
