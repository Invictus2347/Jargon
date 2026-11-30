import Foundation
import Testing
import JargonCore
@testable import JargonRewrite

extension Stubbed {
    @Suite
    struct PrewarmTests {
        private let command = ComposeRequest(mode: .command, original: "make it formal", role: nil, context: nil)

        @Test func promptPrewarmUsesTheExactInstructionsTheRewriteWillUse() async throws {
            let fake = FakeOnDevice()
            let composer = try Fixture.composer(onDevice: fake)
            await composer.prewarm(mode: .prompt, role: Fixture.role, provider: .appleOnDevice)
            _ = try await composer.compose(Fixture.promptRequest(), using: .appleOnDevice)
            // A prewarmed session is only reused when the instructions match byte for byte.
            #expect(fake.recorder.prewarms.count == 1)
            #expect(fake.recorder.prewarms.first == fake.recorder.calls.first?.instructions)
        }

        @Test func commandPrewarmMatchesCommandInstructions() async throws {
            let fake = FakeOnDevice()
            let composer = try Fixture.composer(onDevice: fake)
            await composer.prewarm(mode: .command, role: nil, provider: .appleOnDevice)
            _ = try await composer.compose(command, using: .appleOnDevice)
            #expect(fake.recorder.prewarms.first == fake.recorder.calls.first?.instructions)
        }

        @Test func plainAndUnavailableModelPrewarmNothing() async throws {
            let fake = FakeOnDevice()
            let composer = try Fixture.composer(onDevice: fake)
            await composer.prewarm(mode: .plain, role: nil, provider: .appleOnDevice)
            let off = FakeOnDevice(reason: "Apple Intelligence is off.")
            await (try Fixture.composer(onDevice: off)).prewarm(mode: .prompt, role: Fixture.role, provider: .appleOnDevice)
            #expect(fake.recorder.prewarms.isEmpty && off.recorder.prewarms.isEmpty)
        }

        @Test(arguments: [ProviderID.openAI, .anthropic])
        func remoteWarmUpOpensTheConnectionAndCarriesNothing(_ provider: ProviderID) async throws {
            StubProtocol.reset(.respond(status: 404, body: Data()))
            let composer = try Fixture.composer()
            await composer.prewarm(mode: .prompt, role: Fixture.role, provider: provider)
            let sent = StubProtocol.requests
            #expect(sent.count == 1)
            let request = try #require(sent.first).request
            #expect(request.httpMethod == "HEAD")
            #expect(request.url?.host == (provider == .openAI ? "api.openai.com" : "api.anthropic.com"))
            #expect(request.url?.path == "/")
            #expect(request.allHTTPHeaderFields?.isEmpty ?? true)  // no key, no content type
            #expect(sent.first?.body.isEmpty == true)
            // A second warm-up inside the keep-alive window sends nothing more.
            await composer.prewarm(mode: .command, role: nil, provider: provider)
            #expect(StubProtocol.requests.count == 1)
        }

        @Test(arguments: [ProviderID.openAI, .anthropic])
        func remoteWarmUpRespectsConsentKeyAndMode(_ provider: ProviderID) async throws {
            StubProtocol.reset(.respond(status: 404, body: Data()))
            await (try Fixture.composer(consented: [])).prewarm(mode: .prompt, role: Fixture.role, provider: provider)
            await (try Fixture.composer(keys: [:])).prewarm(mode: .prompt, role: Fixture.role, provider: provider)
            await (try Fixture.composer()).prewarm(mode: .plain, role: nil, provider: provider)
            #expect(StubProtocol.requests.isEmpty)
        }

        @Test func aFailedWarmUpNeverSurfaces() async throws {
            StubProtocol.reset(.fail(.notConnectedToInternet))
            let composer = try Fixture.composer()
            await composer.prewarm(mode: .prompt, role: Fixture.role, provider: .openAI)  // returns, throws nothing
            StubProtocol.reset(.respond(status: 200, body: Fixture.openAIBody("Fixed prompt.")))
            let out = try await composer.compose(Fixture.promptRequest(), using: .openAI)
            #expect(out.text == "Fixed prompt.")
        }
    }
}

@Suite struct SystemModelPrewarmTests {
    /// A prewarmed session exists only when the model is usable; otherwise nothing is built or held.
    @Test func holdsASessionOnlyWhenTheModelIsAvailable() {
        let model = SystemOnDeviceModel()
        model.prewarm(instructions: "Rewrite.")
        #expect(model.hasPrewarmedSession == (model.unavailableReason() == nil))
    }
}
