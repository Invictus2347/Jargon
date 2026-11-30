import Foundation
import JargonCore

/// Wire shapes for the two remote providers, per the vendors' documentation:
/// - Anthropic Messages API, https://platform.claude.com/docs/en/about-claude/models/overview
///   (`claude-haiku-5-5` is the lineup's fastest tier; every Claude id is a pinned snapshot).
/// - OpenAI Responses API, https://developers.openai.com/api/docs/models/gpt-6-luna
///   (`gpt-6-luna`; `reasoning.effort` accepts `none`).
/// Desktop uses the same ids and body shapes: apps/desktop/crates/jargon-direct-api/src/anthropic.rs,
/// lib.rs and protocol.rs. The ids live in `RemoteModels` (JargonCore).
enum RemoteWire {
    static let openAIURL = URL(string: "https://api.openai.com/v1/responses")!
    static let anthropicURL = URL(string: "https://api.anthropic.com/v1/messages")!
    /// jargon-direct-api/src/anthropic.rs
    static let anthropicVersion = "2023-06-01"
    /// Same output budget as desktop (`OUTPUT_TOKENS`). Reasoning/thinking tokens count against it, so effort is pinned low.
    static let maxOutputTokens = 2048
    static let timeout: TimeInterval = 30
    /// Rewrites are short; refuse absurd replies the way desktop does (`16 * 1024`).
    static let maxReplyBytes = 16 * 1024
    /// The most of a response body that is read at all. A rewrite reply is a few KB; the read stops here, so a
    /// misbehaving server cannot make the phone buffer an unbounded body.
    static let maxResponseBytes = 1_000_000

    /// A request that carries nothing: no key, no body, no user text. Sent ahead of a rewrite only to open
    /// the connection (DNS, TCP, TLS) that the real request then reuses.
    static func warmRequest(for provider: ProviderID) -> URLRequest? {
        let url: URL
        switch provider {
        case .openAI: url = openAIURL
        case .anthropic: url = anthropicURL
        case .appleOnDevice: return nil
        }
        guard var parts = URLComponents(url: url, resolvingAgainstBaseURL: false) else { return nil }
        parts.path = "/"
        guard let origin = parts.url else { return nil }
        var req = URLRequest(url: origin)
        req.httpMethod = "HEAD"
        req.timeoutInterval = 10
        req.cachePolicy = .reloadIgnoringLocalCacheData
        return req
    }

    static func request(for provider: ProviderID, key: String, system: String, user: String, maxOutputTokens: Int = RemoteWire.maxOutputTokens) throws
        -> URLRequest
    {
        var req: URLRequest
        let body: [String: Any]
        switch provider {
        case .openAI:
            req = URLRequest(url: openAIURL)
            req.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
            body = [
                "model": RemoteModels.openAI,
                "store": false,
                "stream": false,
                "max_output_tokens": maxOutputTokens,
                "reasoning": ["effort": "none"],
                "truncation": "disabled",
                "input": [["role": "system", "content": system], ["role": "user", "content": user]]
            ]
        case .anthropic:
            req = URLRequest(url: anthropicURL)
            req.setValue(key, forHTTPHeaderField: "x-api-key")
            req.setValue(anthropicVersion, forHTTPHeaderField: "anthropic-version")
            body = [
                "model": RemoteModels.anthropic,
                "max_tokens": maxOutputTokens,
                "stream": false,
                "system": system,
                "messages": [["role": "user", "content": user]],
                // Haiku 5.5 thinks adaptively and thinking counts toward max_tokens (lib.rs).
                "output_config": ["effort": "low"]
            ]
        case .appleOnDevice:
            throw ComposeError.providerUnavailable("Apple on-device does not use the network.")
        }
        req.httpMethod = "POST"
        req.timeoutInterval = timeout
        req.cachePolicy = .reloadIgnoringLocalCacheData
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        req.httpBody = try JSONSerialization.data(withJSONObject: body, options: [.sortedKeys])
        return req
    }

    // MARK: Responses

    /// Reads at most `limit` bytes of a body as it arrives. nil when the body is larger, whether declared up
    /// front (`declaredLength`, -1 when unknown) or found while reading. Nothing past the limit is kept, and the
    /// read stops one byte past it, the first that shows the body is too long.
    static func readBody<Bytes: AsyncSequence>(_ bytes: Bytes, declaredLength: Int64, limit: Int = maxResponseBytes) async throws -> Data?
    where Bytes.Element == UInt8 {
        guard declaredLength <= Int64(limit) else { return nil }
        var body = Data()
        for try await byte in bytes {
            guard body.count < limit else { return nil }
            body.append(byte)
        }
        return body
    }

    /// The reply as JSON, once it is known to come from the model that was asked for.
    static func reply(from data: Data?, provider: ProviderID) throws -> [String: Any] {
        guard let data, let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            throw ComposeError.remote(status: nil, message: "\(provider.title) sent a reply Jargon could not read.")
        }
        guard let requested = provider.model, let reported = root["model"] as? String,
            modelMatches(requested: requested, reported: reported)
        else {
            throw ComposeError.remote(
                status: nil, message: "\(provider.title) answered with a different model than the one Jargon asked for, so the reply was not used.")
        }
        return root
    }

    /// The requested model, or a dated snapshot of it (`<id>-YYYYMMDD` or `<id>-YYYY-MM-DD`). Any other model
    /// is refused, as on desktop (`model_matches`).
    static func modelMatches(requested: String, reported: String) -> Bool {
        if reported == requested { return true }
        guard reported.hasPrefix(requested + "-") else { return false }
        let date = Array(reported.utf8.dropFirst(requested.utf8.count + 1))
        func isDigit(_ b: UInt8) -> Bool { (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(b) }
        switch date.count {
        case 8: return date.allSatisfy(isDigit)
        case 10: return date.enumerated().allSatisfy { $0.offset == 4 || $0.offset == 7 ? $0.element == UInt8(ascii: "-") : isDigit($0.element) }
        default: return false
        }
    }

    static func text(from root: [String: Any], provider: ProviderID) throws -> String {
        let text: String
        switch provider {
        case .anthropic: text = try anthropicText(root)
        case .openAI: text = try openAIText(root)
        case .appleOnDevice: throw ComposeError.providerUnavailable("Apple on-device does not use the network.")
        }
        guard text.utf8.count <= maxReplyBytes else {
            throw ComposeError.remote(status: nil, message: "\(provider.title) sent a reply that is too long to insert.")
        }
        return text
    }

    private static func anthropicText(_ root: [String: Any]) throws -> String {
        switch root["stop_reason"] as? String {
        case "end_turn", "stop_sequence"?: break
        case "refusal"?: throw ComposeError.remote(status: nil, message: "Anthropic declined to rewrite this text.")
        case "max_tokens"?, "model_context_window_exceeded"?:
            throw ComposeError.remote(status: nil, message: "Anthropic's reply was cut off. Try a shorter dictation.")
        default: throw ComposeError.remote(status: nil, message: "Anthropic sent a reply Jargon could not read.")
        }
        let blocks = (root["content"] as? [[String: Any]]) ?? []
        // Thinking blocks are never output.
        return blocks.filter { $0["type"] as? String == "text" }.compactMap { $0["text"] as? String }.joined()
    }

    private static func openAIText(_ root: [String: Any]) throws -> String {
        if let status = root["status"] as? String, status != "completed" {
            let reason = (root["incomplete_details"] as? [String: Any])?["reason"] as? String
            throw ComposeError.remote(
                status: nil,
                message: reason == "max_output_tokens"
                    ? "OpenAI's reply was cut off. Try a shorter dictation."
                    : "OpenAI did not finish the reply.")
        }
        let items = (root["output"] as? [[String: Any]]) ?? []
        var out = ""
        for item in items where item["type"] as? String == "message" {
            for part in (item["content"] as? [[String: Any]]) ?? [] {
                switch part["type"] as? String {
                case "output_text": out += (part["text"] as? String) ?? ""
                case "refusal": throw ComposeError.remote(status: nil, message: "OpenAI declined to rewrite this text.")
                default: break
                }
            }
        }
        return out
    }

    // MARK: Errors

    /// Maps an HTTP failure to words for the user. The provider's `error.message` is deliberately not
    /// shown: it can quote request content. Only the machine-readable type/code is used.
    static func httpError(status: Int, data: Data, provider: ProviderID) -> ComposeError {
        let name = provider.title
        let message: String
        switch status {
        case 400, 422:
            message = "\(name) did not accept this request\(detail(data)). Try again, or shorten what you dictated."
        case 401:
            message = "\(name) rejected your API key. Check the key and try again."
        case 402:
            message = "\(name) says there is a billing problem with this key."
        case 403:
            message = "Your \(name) key is not allowed to use this model."
        case 404:
            message = "\(name) does not offer the model Jargon asked for."
        case 408:
            message = "\(name) took too long to answer."
        case 413:
            message = "What you dictated is too long for \(name)."
        case 429:
            message = "\(name) is rate-limiting this key. Wait a moment and try again."
        case 500...599:
            message = "\(name) is having trouble right now (error \(status)). Try again shortly."
        default:
            message = "\(name) returned an unexpected error (\(status))."
        }
        return .remote(status: status, message: message)
    }

    private static func detail(_ data: Data) -> String {
        guard let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
            let err = root["error"] as? [String: Any]
        else { return "" }
        let tag = (err["type"] as? String) ?? (err["code"] as? String)
        guard let tag, tag.count <= 64, tag.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "_" || $0 == "-" || $0 == "." }) else { return "" }
        return " (\(tag))"
    }

    static func transportError(_ error: Error, provider: ProviderID) -> ComposeError {
        if error is CancellationError { return .cancelled }
        if let known = error as? ComposeError { return known }
        guard let url = error as? URLError else {
            return .remote(status: nil, message: "Could not reach \(provider.title).")
        }
        switch url.code {
        case .cancelled: return .cancelled
        case .timedOut: return .remote(status: nil, message: "\(provider.title) did not answer within 30 seconds.")
        case .notConnectedToInternet, .networkConnectionLost, .dataNotAllowed, .internationalRoamingOff:
            return .remote(status: nil, message: "No internet connection, so \(provider.title) could not be reached.")
        case .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed:
            return .remote(status: nil, message: "Could not reach \(provider.title).")
        case .secureConnectionFailed, .serverCertificateUntrusted, .serverCertificateHasBadDate,
            .serverCertificateHasUnknownRoot, .serverCertificateNotYetValid, .clientCertificateRejected:
            return .remote(status: nil, message: "The secure connection to \(provider.title) failed.")
        default: return .remote(status: nil, message: "Could not reach \(provider.title).")
        }
    }
}
