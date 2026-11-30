import Foundation
import JargonCore
@testable import JargonRewrite

final class MemorySettings: SettingsStore, @unchecked Sendable {
    private let lock = NSLock()
    private var value: JargonSettings
    init(_ value: JargonSettings = JargonSettings()) { self.value = value }
    func load() -> JargonSettings { lock.withLock { value } }
    func save(_ settings: JargonSettings) { lock.withLock { value = settings } }
}

final class MemoryKeychain: KeychainBackend, @unchecked Sendable {
    private let lock = NSLock()
    private var items: [String: String] = [:]
    func read(service: String, account: String) -> String? { lock.withLock { items["\(service)/\(account)"] } }
    func write(_ value: String, service: String, account: String) throws { lock.withLock { items["\(service)/\(account)"] = value } }
    func delete(service: String, account: String) throws { lock.withLock { _ = items.removeValue(forKey: "\(service)/\(account)") } }
}

struct FakeOnDevice: OnDeviceModel {
    var reason: String?
    var reply: String = "ok"
    var recorder: Recorder = Recorder()
    func unavailableReason() -> String? { reason }
    func respond(instructions: String, prompt: String) async throws -> String {
        recorder.record(instructions: instructions, prompt: prompt)
        return reply
    }
    func prewarm(instructions: String) { recorder.recordPrewarm(instructions) }
    final class Recorder: @unchecked Sendable {
        private let lock = NSLock()
        private(set) var calls: [(instructions: String, prompt: String)] = []
        private(set) var prewarms: [String] = []
        func record(instructions: String, prompt: String) { lock.withLock { calls.append((instructions, prompt)) } }
        func recordPrewarm(_ instructions: String) { lock.withLock { prewarms.append(instructions) } }
    }
}

/// Process-wide URLProtocol stub. Suites using it are `.serialized`.
final class StubProtocol: URLProtocol, @unchecked Sendable {
    struct Captured { var request: URLRequest; var body: Data }
    enum Behavior { case respond(status: Int, body: Data, headers: [String: String] = [:]), fail(URLError.Code), hang }
    nonisolated(unsafe) static var behavior: Behavior = .respond(status: 200, body: Data("{}".utf8))
    nonisolated(unsafe) static var captured: [Captured] = []
    static let lock = NSLock()

    static func reset(_ b: Behavior) {
        lock.withLock {
            behavior = b; captured = []
        }
    }
    static var requests: [Captured] { lock.withLock { captured } }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        var body = request.httpBody ?? Data()
        if body.isEmpty, let stream = request.httpBodyStream {
            stream.open(); defer { stream.close() }
            var buf = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable { let n = stream.read(&buf, maxLength: buf.count); if n <= 0 { break }; body.append(buf, count: n) }
        }
        let current = Self.lock.withLock {
            Self.captured.append(Captured(request: request, body: body)); return Self.behavior
        }
        switch current {
        case let .respond(status, data, headers):
            let r = HTTPURLResponse(
                url: request.url!, statusCode: status, httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "application/json"].merging(headers) { _, new in new })!
            client?.urlProtocol(self, didReceive: r, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        case let .fail(code):
            client?.urlProtocol(self, didFailWithError: URLError(code))
        case .hang:
            break
        }
    }
    override func stopLoading() {}
}

enum Fixture {
    static let openAIKey = "sk-test-OPENAI-0123456789"
    static let anthropicKey = "sk-ant-test-ANTHROPIC-0123456789"

    static func session() -> URLSession {
        let c = URLSessionConfiguration.ephemeral
        c.protocolClasses = [StubProtocol.self]
        return URLSession(configuration: c)
    }

    static func composer(
        consented: Set<ProviderID> = [.openAI, .anthropic],
        keys: [ProviderID: String] = [.openAI: openAIKey, .anthropic: anthropicKey],
        readCursor: Bool = true,
        receipts: [ConsentReceipt]? = nil,
        onDevice: FakeOnDevice = FakeOnDevice()
    ) throws -> RewriteComposer {
        var s = JargonSettings()
        for provider in consented { s.grantConsent(for: provider) }
        if let receipts { s.consentReceipts = receipts }
        s.readCursorContext = readCursor
        let keychain = KeychainStore(service: "test", backend: MemoryKeychain())
        for (p, k) in keys { try keychain.setKey(k, for: p) }
        return RewriteComposer(settings: MemorySettings(s), keychain: keychain, session: session(), onDevice: onDevice)
    }

    static let role = RolePreset(
        id: "software_engineer", name: "Software engineer",
        systemPrompt: "Perspective: staff software engineer briefing a coding model.", isBuiltIn: true)

    static func promptRequest(_ text: String = "fix the login bug in the auth module", role: RolePreset? = role) -> ComposeRequest {
        ComposeRequest(mode: .prompt, original: text, role: role, context: nil)
    }

    static func openAIBody(_ text: String, model: String = RemoteModels.openAI) -> Data {
        try! JSONSerialization.data(
            withJSONObject: [
                "model": model, "status": "completed",
                "output": [
                    ["type": "reasoning", "summary": []],
                    [
                        "type": "message", "role": "assistant", "status": "completed",
                        "content": [["type": "output_text", "text": text]]
                    ]
                ]
            ] as [String: Any])
    }

    static func anthropicBody(_ text: String, stop: String = "end_turn", model: String = RemoteModels.anthropic) -> Data {
        try! JSONSerialization.data(
            withJSONObject: [
                "model": model, "type": "message", "role": "assistant", "stop_reason": stop,
                "content": [["type": "thinking", "thinking": "hmm"], ["type": "text", "text": text]]
            ] as [String: Any])
    }

    static func replyBody(_ text: String, provider: ProviderID, model: String? = nil) -> Data {
        provider == .anthropic
            ? anthropicBody(text, model: model ?? RemoteModels.anthropic)
            : openAIBody(text, model: model ?? RemoteModels.openAI)
    }

    static func json(_ data: Data) -> [String: Any] { (try! JSONSerialization.jsonObject(with: data)) as! [String: Any] }
}
