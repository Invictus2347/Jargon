import Foundation
import Synchronization
import JargonCore

/// Rewrites a transcript (Prompt) or applies a spoken instruction to cursor text (Command).
///
/// Gates, in order, before any remote byte leaves the device:
/// 1. the user's consent must be current for the provider, the model and the kind of text this request sends
///    (`consentRequired`);
/// 2. a key must be in the Keychain (`missingKey`);
/// 3. Command context is dropped unless `settings.readCursorContext` is on.
/// Plain mode never reaches a provider. Keys and text are never logged.
public final class RewriteComposer: Composer, ComposerPrewarming, Sendable {
    private let settings: SettingsStore
    private let keychain: KeychainStore
    private let session: URLSession
    private let onDevice: any OnDeviceModel
    private let lastWarmed = Mutex<[ProviderID: ContinuousClock.Instant]>([:])
    /// A connection kept alive by the server for about a minute; a fresher one needs no second warm-up.
    static let warmInterval: Duration = .seconds(25)

    public convenience init(settings: SettingsStore, keychain: KeychainStore = KeychainStore()) {
        self.init(settings: settings, keychain: keychain, session: RewriteComposer.makeSession(), onDevice: SystemOnDeviceModel())
    }

    /// Injection point for tests (stubbed `URLSession`, fake on-device model).
    public init(settings: SettingsStore, keychain: KeychainStore, session: URLSession, onDevice: any OnDeviceModel) {
        self.settings = settings
        self.keychain = keychain
        self.session = session
        self.onDevice = onDevice
    }

    static func makeSession() -> URLSession {
        let c = URLSessionConfiguration.ephemeral
        c.timeoutIntervalForRequest = RemoteWire.timeout
        c.timeoutIntervalForResource = RemoteWire.timeout
        c.urlCache = nil
        c.httpCookieStorage = nil
        c.waitsForConnectivity = false
        return URLSession(configuration: c)
    }

    public func status(of provider: ProviderID) async -> ProviderStatus {
        switch provider {
        case .appleOnDevice:
            let reason = onDevice.unavailableReason()
            return ProviderStatus(id: provider, available: reason == nil, unavailableReason: reason, hasKey: false, consented: true)
        case .openAI, .anthropic:
            let consented = settings.load().hasConsent(for: provider)
            let hasKey = keychain.key(for: provider) != nil
            let reason: String? =
                !hasKey
                ? "Add your \(provider.title) API key."
                : (!consented ? "Allow Jargon to send text to \(provider.title)." : nil)
            return ProviderStatus(id: provider, available: reason == nil, unavailableReason: reason, hasKey: hasKey, consented: consented)
        }
    }

    public func compose(_ request: ComposeRequest, using provider: ProviderID) async throws -> ComposeResult {
        guard request.mode.usesProvider else {
            throw ComposeError.providerUnavailable("Plain mode never uses a rewrite provider.")
        }
        let original = request.original.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !original.isEmpty else { throw ComposeError.emptyResult }
        if Task.isCancelled { throw ComposeError.cancelled }

        let current = settings.load()
        // Remote gates come before anything is read or built.
        let key = try remoteKey(for: provider, covering: request.dataClass, settings: current)

        var request = request
        request.original = original
        let (system, user) = RewritePrompts.build(request, contextAllowed: current.readCursorContext)

        let raw: String
        switch provider {
        case .appleOnDevice:
            if let reason = onDevice.unavailableReason() { throw ComposeError.providerUnavailable(reason) }
            do { raw = try await onDevice.respond(instructions: system, prompt: user) } catch let e as ComposeError { throw e } catch is CancellationError {
                throw ComposeError.cancelled
            } catch { throw ComposeError.providerUnavailable("The on-device model could not finish this rewrite.") }
        case .openAI, .anthropic:
            raw = try await send(provider: provider, key: key ?? "", system: system, user: user)
        }

        if Task.isCancelled { throw ComposeError.cancelled }
        let cleaned = OutputCleaner.clean(raw)
        guard !cleaned.isEmpty else { throw ComposeError.emptyResult }
        return ComposeResult(text: cleaned, provider: provider)
    }

    /// Work the next `compose` would otherwise do on the critical path, started while the user is still
    /// speaking. Same gates as `compose`: Plain does nothing; a remote provider is touched only after
    /// consent and with a key present (its key is not sent, nor any text). Never throws, never blocks.
    public func prewarm(mode: JargonMode, role: RolePreset?, provider: ProviderID) async {
        guard mode.usesProvider, !Task.isCancelled else { return }
        switch provider {
        case .appleOnDevice:
            guard onDevice.unavailableReason() == nil else { return }
            let probe = ComposeRequest(mode: mode, original: "", role: role, context: nil)
            onDevice.prewarm(instructions: RewritePrompts.build(probe, contextAllowed: false).system)
        case .openAI, .anthropic:
            guard (try? remoteKey(for: provider, covering: ConsentDataClass(for: mode), settings: settings.load())) != nil,
                let request = RemoteWire.warmRequest(for: provider), claimWarmSlot(provider)
            else { return }
            _ = try? await session.data(for: request)  // the answer (a 4xx) is irrelevant; the open connection is the point
        }
    }

    private func claimWarmSlot(_ provider: ProviderID) -> Bool {
        lastWarmed.withLock { warmed in
            let now = ContinuousClock.now
            if let last = warmed[provider], last.duration(to: now) < Self.warmInterval { return false }
            warmed[provider] = now
            return true
        }
    }

    /// Consent first, then the key. `nil` for the on-device provider.
    private func remoteKey(for provider: ProviderID, covering dataClass: ConsentDataClass, settings current: JargonSettings) throws -> String? {
        guard provider.isRemote else { return nil }
        guard current.hasConsent(for: provider, covering: dataClass) else { throw ComposeError.consentRequired(provider) }
        guard let key = keychain.key(for: provider) else { throw ComposeError.missingKey(provider) }
        return key
    }

    /// "Test key": one tiny request (16 output tokens, fixed text, no user content) with the same
    /// consent and key checks as `compose`. Success means the provider accepted the key and model.
    /// Only ever called from an explicit user action, never automatically.
    public func verify(_ provider: ProviderID) async -> Result<Void, ComposeError> {
        do {
            if provider == .appleOnDevice {
                if let reason = onDevice.unavailableReason() { return .failure(.providerUnavailable(reason)) }
                return .success(())
            }
            // The test sends a fixed message and none of the user's text, so Prompt consent is the least it needs.
            guard let key = try remoteKey(for: provider, covering: .dictatedText, settings: settings.load()) else {
                return .failure(.providerUnavailable("Nothing to test."))
            }
            _ = try await send(
                provider: provider, key: key, system: "Reply with the single word OK.", user: "Connection test.",
                maxOutputTokens: 16, requireCompleteReply: false)
            return .success(())
        } catch let e as ComposeError {
            return .failure(e)
        } catch {
            return .failure(RemoteWire.transportError(error, provider: provider))
        }
    }

    private func send(
        provider: ProviderID, key: String, system: String, user: String,
        maxOutputTokens: Int = RemoteWire.maxOutputTokens, requireCompleteReply: Bool = true
    ) async throws -> String {
        let req = try RemoteWire.request(for: provider, key: key, system: system, user: user, maxOutputTokens: maxOutputTokens)
        let body: Data?, response: URLResponse
        do {
            let bytes: URLSession.AsyncBytes
            (bytes, response) = try await session.bytes(for: req)
            body = try await RemoteWire.readBody(bytes, declaredLength: response.expectedContentLength)
            // Stop the transfer; leaving it to finish would keep downloading a body that is already refused.
            if body == nil { bytes.task.cancel() }
        } catch {
            throw RemoteWire.transportError(error, provider: provider)
        }
        guard let http = response as? HTTPURLResponse else {
            throw ComposeError.remote(status: nil, message: "\(provider.title) sent a reply Jargon could not read.")
        }
        guard (200..<300).contains(http.statusCode) else {
            // An error body that is too large is not worth reading: the status already says what went wrong.
            throw RemoteWire.httpError(status: http.statusCode, data: body ?? Data(), provider: provider)
        }
        let reply = try RemoteWire.reply(from: body, provider: provider)
        // A connection test only needs the provider to accept the key, model and request shape.
        guard requireCompleteReply else { return "" }
        return try RemoteWire.text(from: reply, provider: provider)
    }
}

/// A `Composer` that can start its slow first steps early (model load, TLS handshake). Optional, so the
/// `Composer` contract stays as it is.
public protocol ComposerPrewarming: Sendable {
    func prewarm(mode: JargonMode, role: RolePreset?, provider: ProviderID) async
}
