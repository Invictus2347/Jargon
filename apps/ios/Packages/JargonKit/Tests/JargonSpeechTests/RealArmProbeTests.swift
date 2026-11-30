#if os(iOS)
import Foundation
import JargonCore
import Testing
@testable import JargonSpeech

/// Opt-in (TEST_RUNNER_JARGON_REAL_ARM=1): drives the real SessionAudioCapture on the iOS runtime.
/// Proves the main actor stays responsive during arm and reports how arm ended. On a Simulator whose
/// host Mac has not allowed microphone access the HAL stalls; iOS itself then aborts the process
/// about 10 s after the stall begins, so this is not run by default.
@Suite struct RealArmProbeTests {
    @Test @MainActor func armKeepsMainActorResponsive() async throws {
        guard ProcessInfo.processInfo.environment["JARGON_REAL_ARM"] == "1" else { return }
        struct Allow: SpeechPermissions {
            func requestMicrophone() async -> Bool { true }
            func requestSpeech() async -> SpeechPermission { .authorized }
        }
        let engine = LiveSpeechEngine(
            capture: SessionAudioCapture(), permissions: Allow(),
            backendFactory: { _, _, _ in throw SpeechError.unavailable("unused") },
            armTimeout: .seconds(6))
        let ticks = Counter()
        let ticker = Task { @MainActor in while !Task.isCancelled { ticks.add(); try? await Task.sleep(for: .milliseconds(50)) } }
        let start = ContinuousClock.now
        var outcome = "armed"
        do { try await engine.arm() } catch { outcome = "threw \(error)" }
        let elapsed = ContinuousClock.now - start
        ticker.cancel()
        print("REAL-ARM outcome=\(outcome) elapsed=\(elapsed) mainActorTicks=\(ticks.value) status=\(engine.status) route=\(engine.inputRouteName ?? "nil")")
        #expect(ticks.value > 10)  // the main actor kept running while audio setup was in flight
        engine.disarm()
    }
}
#endif
