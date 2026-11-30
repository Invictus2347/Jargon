import Foundation
import Synchronization

struct DeadlineExceeded: Error, Equatable {}

/// First-wins race between `work` and a timer. Unlike a task group it never waits for the loser, so a
/// speech or network call that ignores cancellation cannot keep the session stuck past its deadline.
/// Cancelling the calling task resumes with `CancellationError` and cancels `work`.
/// Unlike `JargonSpeech`'s `withDeadline`, the loser is cancelled once the race is decided, because nothing here
/// needs a late result and the session must not keep a hung speech or network call alive.
func withDeadline<T: Sendable>(
    seconds: TimeInterval,
    clock: any Clock<Duration> = ContinuousClock(),
    _ work: @escaping @MainActor @Sendable () async throws -> T
) async throws -> T {
    let gate = DeadlineGate<T>()
    return try await withTaskCancellationHandler {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<T, Error>) in
            gate.install(continuation)
            let workTask = Task { @MainActor in
                do { gate.finish(.success(try await work())) } catch { gate.finish(.failure(error)) }
            }
            gate.onFinish { workTask.cancel() }
            let timer = Task {
                try? await clock.sleep(for: .seconds(seconds))
                gate.finish(.failure(DeadlineExceeded()))
            }
            gate.onFinish { timer.cancel() }
        }
    } onCancel: {
        gate.finish(.failure(CancellationError()))
    }
}

private final class DeadlineGate<T: Sendable>: Sendable {
    private struct State {
        var continuation: CheckedContinuation<T, Error>?
        var early: Result<T, Error>?
        var finished = false
        var cleanups: [@Sendable () -> Void] = []
    }
    private let state = Mutex(State())

    func install(_ c: CheckedContinuation<T, Error>) {
        let early: Result<T, Error>? = state.withLock { s in
            if s.early == nil { s.continuation = c }
            return s.early
        }
        if let early { c.resume(with: early) }
    }

    func onFinish(_ cleanup: @escaping @Sendable () -> Void) {
        let runNow = state.withLock { s in
            if !s.finished { s.cleanups.append(cleanup) }
            return s.finished
        }
        if runNow { cleanup() }
    }

    func finish(_ result: Result<T, Error>) {
        let (continuation, cleanups) = state.withLock { s -> (CheckedContinuation<T, Error>?, [@Sendable () -> Void]) in
            guard !s.finished else { return (nil, []) }
            s.finished = true
            let c = s.continuation.take()
            if c == nil { s.early = result }
            defer { s.cleanups = [] }
            return (c, s.cleanups)
        }
        continuation?.resume(with: result)
        cleanups.forEach { $0() }
    }
}
