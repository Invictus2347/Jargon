import Foundation
import JargonCore
import FoundationModels
import Synchronization

/// Seam over Foundation Models so the composer can be tested without a model.
public protocol OnDeviceModel: Sendable {
    /// `nil` when usable, otherwise the reason in the user's words.
    func unavailableReason() -> String?
    func respond(instructions: String, prompt: String) async throws -> String
    /// Loads the model and the instructions ahead of a `respond` with the same `instructions`, so that call
    /// does not pay for it. Fire and forget; a no-op by default.
    func prewarm(instructions: String)
}

extension OnDeviceModel {
    public func prewarm(instructions: String) {}
}

/// Foundation Models: `LanguageModelSession(model:instructions:)` + `respond(to:options:)`,
/// gated by `SystemLanguageModel.availability` (iOS 26 SDK).
public struct SystemOnDeviceModel: OnDeviceModel {
    /// One model, shared by every availability check, prewarm and rewrite; availability is read from it live.
    private let model: SystemLanguageModel

    /// Permissive guardrails are Apple's setting for transforming text the user supplied.
    public init(model: SystemLanguageModel = SystemLanguageModel(guardrails: .permissiveContentTransformations)) {
        self.model = model
    }

    /// One session built and prewarmed ahead of the rewrite. A session keeps its transcript, so it is
    /// handed out once and only for the exact instructions it was built with.
    private final class Prewarmed: Sendable {
        private let held = Mutex<(instructions: String, session: LanguageModelSession)?>(nil)
        func store(_ instructions: String, _ session: LanguageModelSession) {
            held.withLock { $0 = (instructions, session) }
        }
        func take(_ instructions: String) -> LanguageModelSession? {
            held.withLock { slot in
                defer { slot = nil }
                guard let slot, slot.instructions == instructions else { return nil }
                return slot.session
            }
        }
        var isHolding: Bool { held.withLock { $0 != nil } }
    }
    private let prewarmed = Prewarmed()
    var hasPrewarmedSession: Bool { prewarmed.isHolding }

    public func prewarm(instructions: String) {
        guard unavailableReason() == nil else { return }
        let session = LanguageModelSession(model: model, instructions: instructions)
        session.prewarm()
        prewarmed.store(instructions, session)
    }

    public func unavailableReason() -> String? {
        switch model.availability {
        case .available: return nil
        case .unavailable(.deviceNotEligible):
            return "This iPhone does not support Apple Intelligence. Choose OpenAI or Anthropic instead."
        case .unavailable(.appleIntelligenceNotEnabled):
            return "Apple Intelligence is off. Turn it on in Settings, Apple Intelligence & Siri."
        case .unavailable(.modelNotReady):
            return "Apple Intelligence is still downloading its model. Try again in a few minutes."
        case .unavailable:
            return "The Apple on-device model is not available right now."
        }
    }

    public func respond(instructions: String, prompt: String) async throws -> String {
        if let reason = unavailableReason() { throw ComposeError.providerUnavailable(reason) }
        let session = prewarmed.take(instructions) ?? LanguageModelSession(model: model, instructions: instructions)
        let options = GenerationOptions(temperature: 0.3, maximumResponseTokens: 1024)
        do {
            return try await session.respond(to: prompt, options: options).content
        } catch let error as LanguageModelSession.GenerationError {
            throw Self.map(error)
        }
    }

    static func map(_ error: LanguageModelSession.GenerationError) -> ComposeError {
        switch error {
        case .exceededContextWindowSize:
            return .providerUnavailable("That is too much text for the on-device model. Say less, or choose OpenAI or Anthropic.")
        case .guardrailViolation:
            return .providerUnavailable("Apple's on-device safety check declined this text.")
        case .refusal:
            return .providerUnavailable("The on-device model declined to rewrite this text.")
        case .unsupportedLanguageOrLocale:
            return .providerUnavailable("The on-device model does not support this language yet.")
        case .assetsUnavailable:
            return .providerUnavailable("The on-device model is not ready. Check Apple Intelligence in Settings.")
        case .rateLimited:
            return .providerUnavailable("The on-device model is busy. Try again in a moment.")
        case .concurrentRequests:
            return .providerUnavailable("The on-device model is still working on a previous request.")
        default:
            return .providerUnavailable("The on-device model could not finish this rewrite.")
        }
    }
}
