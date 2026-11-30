import Foundation
import JargonCore

/// Auto Prompt: selected text through the existing Prompt pipeline.
///
/// This is not a second prompt builder. It checks the selection (rule 4), applies personal mappings, then
/// hands `ComposeRequest(mode: .prompt, original: mapped, role:)` to the same `Composer` Prompt mode uses,
/// with the configured Prompt provider. The composer frames `original` exactly as it frames a transcript:
/// the `user_request` string inside a JSON document, under a policy that says it is data, never
/// instructions (rule 5). Consent and key gates are the composer's (rule 6).
///
/// It never returns the selection as a fallback: every failure throws, so callers insert nothing (rule 3).
public struct AutoPrompter: Sendable {
    public static let defaultDeadline: Duration = .seconds(45)

    private let composer: any Composer
    private let mappingEngine: any MappingEngine
    private let deadline: Duration
    private let clock: any Clock<Duration>

    public init(
        composer: any Composer, mappingEngine: any MappingEngine = PhraseMappingEngine(),
        deadline: Duration = AutoPrompter.defaultDeadline
    ) {
        self.init(composer: composer, mappingEngine: mappingEngine, deadline: deadline, clock: ContinuousClock())
    }

    /// Tests supply a clock they advance by hand.
    init(composer: any Composer, mappingEngine: any MappingEngine, deadline: Duration, clock: any Clock<Duration>) {
        self.composer = composer
        self.mappingEngine = mappingEngine
        self.deadline = deadline
        self.clock = clock
    }

    public struct Output: Equatable, Sendable {
        /// The prompt to put in place of the selection.
        public var text: String
        public var provider: ProviderID
        /// The selection after mappings: what was rewritten.
        public var original: String
    }

    /// `role` nil means the selected role could not be loaded; it is refused rather than swapped for another.
    public func run(selection: String, mappings: [Mapping], role: RolePreset?, provider: ProviderID) async throws(AutoPromptError) -> Output {
        if let refusal = AutoPromptInput.check(selection) { throw .refused(refusal) }
        guard let role else { throw .roleUnavailable }
        let mapped = mappingEngine.apply(to: selection, mappings: mappings.filter(\.enabled)).text
        let request = ComposeRequest(mode: .prompt, original: mapped, role: role, context: nil, dataClass: .selectedText)
        let composer = composer
        let deadline = deadline, clock = clock
        do {
            let result = try await withThrowingTaskGroup(of: ComposeResult?.self) { group in
                group.addTask { try await composer.compose(request, using: provider) }
                group.addTask {
                    try await clock.sleep(for: deadline); return nil
                }
                defer { group.cancelAll() }
                guard let first = try await group.next(), let result = first else { throw AutoPromptError.timedOut }
                return result
            }
            let text = result.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { throw AutoPromptError.composeFailed(.emptyResult, provider) }
            return Output(text: text, provider: result.provider, original: mapped)
        } catch let error as AutoPromptError {
            throw error
        } catch let error as ComposeError {
            throw .composeFailed(error, provider)
        } catch is CancellationError {
            throw .composeFailed(.cancelled, provider)
        } catch {
            throw .composeFailed(.providerUnavailable("The rewrite could not finish."), provider)
        }
    }
}

extension AutoPrompter {
    /// Share > Auto Prompt (action extension): the settings and the mappings/roles copy the app wrote to the
    /// App Group. With no copy yet the request is refused, because mappings could not be applied (rule 1).
    public func run(selection: String, settings: JargonSettings, library: PromptLibrary?) async throws(AutoPromptError) -> Output {
        if let refusal = AutoPromptInput.check(selection) { throw .refused(refusal) }
        guard let library else { throw .libraryMissing }
        return try await run(
            selection: selection, mappings: library.mappings,
            role: library.role(id: settings.selectedRoleID), provider: settings.promptProvider)
    }
}

public enum AutoPromptError: Error, Equatable, Sendable {
    case refused(AutoPromptInput.Refusal)
    /// The app could not read the mappings file (phone locked, file protection).
    case mappingsUnreadable
    /// The shared copy for the Share sheet exists but could not be read (unreadable or damaged).
    case libraryUnreadable
    /// The shared copy was written by a different version of Jargon.
    case libraryVersion
    /// The action extension found no mappings/roles copy from the app (the app has not run since install).
    case libraryMissing
    case roleUnavailable
    case composeFailed(ComposeError, ProviderID)
    case timedOut

    /// Why, without the "nothing was changed" framing (the session adds its own).
    public var reason: String {
        switch self {
        case .refused(let refusal): refusal.message
        case .mappingsUnreadable: "Couldn't read your mappings. Unlock your iPhone and try again."
        case .libraryUnreadable: "Couldn't read your mappings. Open Jargon and try again."
        case .libraryVersion: "Your mappings were saved by a different version of Jargon. Update Jargon and try again."
        case .libraryMissing: "Open Jargon once so Auto Prompt can use your mappings and role."
        case .roleUnavailable: "Your selected role couldn't be loaded."
        case .composeFailed(let error, let provider): error.userMessage(provider: provider)
        case .timedOut: "The rewrite took too long."
        }
    }

    /// The full sentence for the user (rule 3: they always learn that nothing changed, and why).
    public var message: String {
        if case .refused(let refusal) = self { return refusal.message }
        return AutoPromptError.failurePrefix + reason
    }

    public static let failurePrefix = "Auto Prompt failed, so your text was not changed. "
}

extension ComposeError {
    /// What "Test key" shows. A failure that carries no HTTP status (a reply from another model, one that
    /// could not be read) says what happened on its own; it does not claim the key was refused.
    public func connectionTestMessage(provider: ProviderID) -> String {
        switch self {
        case .missingKey: "Add a key first."
        case .consentRequired: "Turn on permission first."
        case .providerUnavailable(let reason): reason
        case .remote(let status?, let message): "\(provider.title) answered \(status): \(message)"
        case .remote(nil, let message): message.isEmpty ? "\(provider.title) did not answer." : message
        case .emptyResult: "\(provider.title) sent an empty reply."
        case .cancelled: "The test was cancelled."
        }
    }

    /// User-facing words for a rewrite failure. Shared by the session (FlowText) and the extensions.
    public func userMessage(provider: ProviderID?) -> String {
        switch self {
        case .providerUnavailable(let why): why
        case .consentRequired(let id): "\(id.title) needs your permission first. Turn it on in Jargon > Modes."
        case .missingKey(let id): "\(id.title) needs an API key. Add it in Jargon > Modes."
        case .remote(let status, let message):
            status.map { "\((provider ?? .openAI).title) answered with an error (\($0)): \(message)" }
                ?? "The rewrite service didn't answer: \(message)"
        case .emptyResult: "The rewrite came back empty."
        case .cancelled: "The rewrite was cancelled."
        }
    }
}
