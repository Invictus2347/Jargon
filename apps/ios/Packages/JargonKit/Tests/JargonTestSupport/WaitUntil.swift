/// Yields to other tasks until `condition` holds, so a test waits for the state it needs instead of
/// sleeping for a guessed time. Returns false if it still does not hold after `timeout` (a failure
/// guard only; nothing depends on how long it takes).
@MainActor
public func waitUntil(timeout: Duration = .seconds(10), _ condition: @MainActor () -> Bool) async -> Bool {
    let limit = ContinuousClock.now + timeout
    while !condition() {
        if ContinuousClock.now > limit { return false }
        await Task.yield()
    }
    return true
}

/// Suspends until the surrounding task is cancelled, like a provider that never answers.
public func suspendUntilCancelled() async throws {
    let (stream, continuation) = AsyncStream<Void>.makeStream()
    defer { continuation.finish() }
    for await _ in stream {}  // nothing is ever sent, so this ends only when the task is cancelled
    try Task.checkCancellation()
}

/// One-shot latch for one waiter: `wait()` suspends until `open()` has been called.
public final class Gate: Sendable {
    private let stream: AsyncStream<Void>
    private let continuation: AsyncStream<Void>.Continuation

    public init() { (stream, continuation) = AsyncStream<Void>.makeStream() }

    public func open() {
        continuation.yield()
        continuation.finish()
    }

    public func wait() async {
        for await _ in stream { return }
    }
}
