import Foundation
import os

/// One value built ahead of the moment it is needed (a prepared `SpeechAnalyzer`, say), so the tap that
/// needs it does not pay for loading it. Single use: `take` removes it.
///
/// - `warm` starts building unless the same key is already built or building. A different key replaces
///   (and disposes) the old one.
/// - `take` returns the value for the key. If it is still being built it waits for that build instead of
///   starting a second one, which is always faster than starting over. A value older than `ttl` is
///   disposed rather than handed out: whatever it holds may have gone stale while the session sat armed.
/// - A build that returns nil leaves nothing behind, so the caller falls back to building it itself.
final class WarmSlot<Value: Sendable>: Sendable {
    struct Key: Hashable, Sendable {
        let locale: String
        let vocabulary: [String]
    }

    private struct Entry: Sendable {
        let key: Key
        let startedAt: ContinuousClock.Instant
        let task: Task<Value?, Never>
    }

    private let state = OSAllocatedUnfairLock<Entry?>(initialState: nil)
    private let ttl: Duration
    private let dispose: @Sendable (Value) async -> Void
    private let now: @Sendable () -> ContinuousClock.Instant

    /// `now` is injectable so expiry can be tested without sleeping.
    init(
        ttl: Duration, now: @escaping @Sendable () -> ContinuousClock.Instant = { .now },
        dispose: @escaping @Sendable (Value) async -> Void
    ) {
        self.ttl = ttl
        self.now = now
        self.dispose = dispose
    }

    func warm(_ key: Key, make: @escaping @Sendable () async -> Value?) {
        let (started, old): (Bool, Entry?) = state.withLock { current in
            if let c = current, c.key == key, c.startedAt.duration(to: now()) < ttl { return (false, nil) }  // already warm
            let old = current
            current = Entry(key: key, startedAt: now(), task: Task(priority: .utility) { await make() })
            return (true, old)
        }
        if started, let old { retire(old) }
    }

    func take(_ key: Key) async -> Value? {
        let taken: Entry? = state.withLock { current in
            guard let c = current, c.key == key else { return nil }
            current = nil
            return c
        }
        guard let taken else { return nil }
        if taken.startedAt.duration(to: now()) >= ttl { retire(taken); return nil }
        return await taken.task.value
    }

    func discard() {
        let old: Entry? = state.withLock { current in
            defer { current = nil }
            return current
        }
        if let old { retire(old) }
    }

    /// True while a value is built or being built for `key` (tests).
    func isWarm(_ key: Key) -> Bool { state.withLock { $0?.key == key } }

    private func retire(_ entry: Entry) {
        let dispose = dispose
        Task.detached(priority: .utility) {
            if let value = await entry.task.value { await dispose(value) }
        }
    }
}
