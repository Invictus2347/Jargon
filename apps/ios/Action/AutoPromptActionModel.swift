import UIKit
import Observation
import UniformTypeIdentifiers
import JargonCore
import JargonRewrite

@MainActor @Observable
final class AutoPromptActionModel {
    enum Phase: Equatable {
        case loading
        case working(ProviderID)
        case done(AutoPrompter.Output)
        case failed(String)
    }

    private(set) var phase: Phase = .loading
    private(set) var copied = false
    @ObservationIgnored var finish: ((String?) -> Void)?
    @ObservationIgnored private var finished = false
    @ObservationIgnored private var work: Task<Void, Never>?

    /// Starts the rewrite for what the share handed us. Returns once the phase is final.
    func run(_ shared: SharedText) async {
        switch shared {
        case .none:
            phase = .failed("No text came with this share. Select text, tap Share…, then Auto Prompt.")
        case .link:
            phase = .failed("This share is a link, not text. Select the words you want rewritten, tap Share…, then Auto Prompt.")
        case .tooLarge:
            let limit = AutoPromptInput.maxCharacters.formatted(.number.grouping(.automatic))
            phase = .failed("That is far more text than Auto Prompt takes (up to \(limit) characters), so nothing was changed. Select less text.")
        case .text(let text):
            await rewrite(text)
        }
    }

    private func rewrite(_ text: String) async {
        if let refusal = AutoPromptInput.check(text) { phase = .failed(refusal.message); return }
        let settingsStore = AppGroupSettingsStore()
        let settings = settingsStore.load()
        guard settingsStore.isShared else { phase = .failed(AutoPromptError.libraryMissing.message); return }
        let library: PromptLibrary
        switch Self.loadLibrary({ try PromptLibraryFile().read() }) {
        case .success(let loaded): library = loaded
        case .failure(let error): phase = .failed(error.message); return
        }
        let keychain = KeychainStore(accessGroup: KeychainStore.sharedAccessGroup())
        let composer = RewriteComposer(settings: settingsStore, keychain: keychain)
        phase = .working(settings.promptProvider)
        // Kept so Done can cancel it: closing the sheet must stop a request that is still on its way out.
        let task = Task { [weak self] in
            let next: Phase
            do throws(AutoPromptError) {
                next = .done(try await AutoPrompter(composer: composer).run(selection: text, settings: settings, library: library))
            } catch {
                next = .failed(error.message)
            }
            guard !Task.isCancelled else { return }
            self?.phase = next
        }
        work = task
        await task.value
    }

    /// A copy that exists but cannot be read, or that another version wrote, is not the same as the app never
    /// having written one.
    static func loadLibrary(_ read: () throws -> PromptLibrary?) -> Result<PromptLibrary, AutoPromptError> {
        do {
            guard let library = try read() else { return .failure(.libraryMissing) }
            return .success(library)
        } catch PromptLibraryFile.Failure.unreadable {
            return .failure(.libraryUnreadable)
        } catch PromptLibraryFile.Failure.schemaMismatch {
            return .failure(.libraryVersion)
        } catch {
            return .failure(.libraryMissing)
        }
    }

    func copy() {
        guard case .done(let out) = phase else { return }
        // Same as the app: device-local and short-lived, since prompts can hold private text.
        UIPasteboard.general.setItems(
            [[UTType.utf8PlainText.identifier: out.text]],
            options: [
                .localOnly: true, .expirationDate: Date().addingTimeInterval(120)
            ])
        copied = true
    }

    func replace() {
        guard case .done(let out) = phase else { return }
        complete(out.text)
    }

    func close() {
        work?.cancel()
        complete(nil)
    }

    /// The extension context completes once. A second tap (Replace twice, Replace then Done) is ignored.
    private func complete(_ returned: String?) {
        guard !finished else { return }
        finished = true
        finish?(returned)
    }
}
