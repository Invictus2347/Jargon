import Foundation
import Testing
@testable import JargonCore

@Suite("Consent receipts")
struct ConsentTests {
    private let grantedAt = Date(timeIntervalSince1970: 1_800_000_000)

    @Test func grantingRecordsProviderModelScopeAndTime() {
        var s = JargonSettings()
        s.grantConsent(for: .anthropic, at: grantedAt)
        #expect(
            s.consentReceipts == [
                ConsentReceipt(
                    provider: .anthropic, model: RemoteModels.anthropic,
                    scope: ConsentReceipt.currentScope, grantedAt: grantedAt)
            ])
        #expect(s.hasConsent(for: .anthropic))
        #expect(!s.hasConsent(for: .openAI))
    }

    @Test func grantingAgainReplacesTheReceiptAndRevokingRemovesIt() {
        var s = JargonSettings()
        s.grantConsent(for: .openAI, at: grantedAt)
        s.grantConsent(for: .openAI, at: grantedAt.addingTimeInterval(60))
        #expect(s.consentReceipts.count == 1)
        #expect(s.consentReceipts.first?.grantedAt == grantedAt.addingTimeInterval(60))
        s.revokeConsent(for: .openAI)
        #expect(!s.hasConsent(for: .openAI))
        #expect(s.consentReceipts.isEmpty)
    }

    @Test func theOnDeviceProviderNeverHoldsAReceipt() {
        var s = JargonSettings()
        s.grantConsent(for: .appleOnDevice)
        #expect(s.consentReceipts.isEmpty)
        #expect(!s.hasConsent(for: .appleOnDevice))
    }

    @Test func aReceiptForAnotherModelNoLongerCovers() {
        var s = JargonSettings()
        s.consentReceipts = [ConsentReceipt(provider: .openAI, model: "gpt-6-astra", grantedAt: grantedAt)]
        #expect(!s.hasConsent(for: .openAI))
        s.grantConsent(for: .openAI)
        #expect(s.hasConsent(for: .openAI))
    }

    @Test func aReceiptThatDoesNotCoverEveryDataClassNoLongerCovers() {
        var s = JargonSettings()
        let beforeAutoPrompt: Set<ConsentDataClass> = [.dictatedText, .commandInstruction]
        s.consentReceipts = [ConsentReceipt(provider: .openAI, model: RemoteModels.openAI, scope: beforeAutoPrompt)]
        #expect(!s.hasConsent(for: .openAI))
    }

    @Test func receiptsSurviveASaveAndLoad() throws {
        var s = JargonSettings()
        s.grantConsent(for: .openAI, at: grantedAt)
        s.grantConsent(for: .anthropic, at: grantedAt)
        let data = try JSONEncoder().encode(s)
        #expect(AppGroupSettingsStore.decode(data) == s)
    }

    @Test func consentSavedAsAPlainSetMigratesForWhatTheOldTextDisclosed() {
        let json = #"{"defaultMode":"prompt","consentedProviders":["openAI","anthropic"]}"#
        let loaded = AppGroupSettingsStore.decode(Data(json.utf8))
        for provider in [ProviderID.openAI, .anthropic] {
            #expect(loaded.hasConsent(for: provider, covering: .dictatedText))
            #expect(loaded.hasConsent(for: provider, covering: .commandInstruction))
            // The old text never said Auto Prompt sends selected text, so it asks the first time.
            #expect(!loaded.hasConsent(for: provider, covering: .selectedText))
            #expect(!loaded.hasConsent(for: provider))
        }
        #expect(loaded.consentReceipts.map(\.model) == [RemoteModels.anthropic, RemoteModels.openAI])
        #expect(loaded.defaultMode == .prompt)
    }

    @Test func aMigratedReceiptIsTheSameInEveryProcessAndEveryLoad() {
        let data = Data(#"{"consentedProviders":["openAI"]}"#.utf8)
        let first = AppGroupSettingsStore.decode(data), second = AppGroupSettingsStore.decode(data)
        #expect(first == second)
        #expect(first.consentReceipts.first?.grantedAt == .distantPast)
    }

    @Test func loadingLegacyConsentSavesTheReceiptOnce() throws {
        let suite = "jargon.test.\(UUID().uuidString)"
        defer { UserDefaults().removePersistentDomain(forName: suite) }
        let defaults = try #require(UserDefaults(suiteName: suite))
        defaults.set(Data(#"{"consentedProviders":["anthropic"]}"#.utf8), forKey: AppGroupSettingsStore.key)
        let store = AppGroupSettingsStore(suiteName: suite)
        let loaded = store.load()
        let raw = try #require(defaults.data(forKey: AppGroupSettingsStore.key))
        #expect(!String(decoding: raw, as: UTF8.self).contains("consentedProviders"))
        #expect(try JSONDecoder().decode(JargonSettings.self, from: raw) == loaded)
        #expect(store.load() == loaded)
    }

    @Test func grantingForAScopeCoversOnlyThatScope() {
        var s = JargonSettings()
        s.grantConsent(for: .openAI, scope: [.selectedText])
        #expect(s.hasConsent(for: .openAI, covering: .selectedText))
        #expect(!s.hasConsent(for: .openAI, covering: .dictatedText))
    }

    @Test func theDisclosureNamesEveryKindOfTextIncludingAutoPrompt() {
        let text = ConsentReceipt.disclosure(for: .openAI)
        #expect(text.contains("Jargon asks OpenAI for \(RemoteModels.openAI)."))
        #expect(text.contains("Prompt mode sends what you said"))
        #expect(text.contains("Command mode sends your spoken instruction"))
        #expect(text.contains("Auto Prompt, from the keyboard, the Share sheet and inside Jargon, sends the text you select to OpenAI"))
        #expect(text.contains("Audio is never sent"))
    }

    @Test(arguments: ConsentDataClass.allCases)
    func theDisclosureHasOneSentencePerKindOfTextInTheScope(_ dataClass: ConsentDataClass) {
        let only = ConsentReceipt.disclosure(for: .anthropic, scope: [dataClass])
        let all = ConsentReceipt.disclosure(for: .anthropic)
        let sentence = Dictionary(uniqueKeysWithValues: [
            (ConsentDataClass.dictatedText, "Prompt mode sends"),
            (.commandInstruction, "Command mode sends"),
            (.selectedText, "Auto Prompt, from the keyboard")
        ])
        for other in ConsentDataClass.allCases {
            #expect(only.contains(sentence[other]!) == (other == dataClass), "\(other) in \(dataClass)-only text")
            #expect(all.contains(sentence[other]!))
        }
    }
}
