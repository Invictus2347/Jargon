import Synchronization
import UIKit
import os

/// Opens a URL from a keyboard extension, which has no public API for it.
/// Technique: find the UIApplication instance on the responder chain (or, if the chain
/// does not reach it, via the `sharedApplication` class method) and call
/// `-openURL:options:completionHandler:` through its IMP. The older `-openURL:` stopped working in iOS 18.
/// This is an App Review risk and is recorded as such; callers must have a manual fallback.
enum AppOpener {
    private static let log = Logger(subsystem: "com.jargon.ios.keyboard", category: "open")

    typealias Completion = @convention(block) (Bool) -> Void
    private typealias OpenIMP = @convention(c) (AnyObject, Selector, NSURL, NSDictionary, Completion?) -> Void

    enum Outcome: Equatable { case opened, refused, unavailable }

    @MainActor
    static func open(_ url: URL, from responder: UIResponder) async -> Outcome {
        guard let application = findApplication(from: responder) else {
            log.error("no UIApplication reachable")
            return .unavailable
        }
        let selector = NSSelectorFromString("openURL:options:completionHandler:")
        guard application.responds(to: selector) else {
            log.error("UIApplication does not respond to openURL:options:completionHandler:")
            return .unavailable
        }
        guard let method = class_getInstanceMethod(object_getClass(application), selector) else { return .unavailable }
        let imp = unsafeBitCast(method_getImplementation(method), to: OpenIMP.self)

        return await withCheckedContinuation { continuation in
            let gate = OnceGate(continuation)
            let completion = makeCompletion(gate)
            imp(application, selector, url as NSURL, [:] as NSDictionary, completion)
            // No callback in 2.5 s is treated as a refusal so the manual instructions appear. They dismiss
            // themselves as soon as the app reports a live session.
            DispatchQueue.main.asyncAfter(deadline: .now() + 2.5) { gate.resume(.refused) }
        }
    }

    /// Nonisolated so the block is not main-actor isolated: UIKit may invoke it on any queue.
    nonisolated private static func makeCompletion(_ gate: OnceGate) -> Completion {
        { success in gate.resume(success ? .opened : .refused) }
    }

    @MainActor
    private static func findApplication(from responder: UIResponder) -> UIApplication? {
        var current: UIResponder? = responder
        while let r = current {
            if let app = r as? UIApplication { log.debug("found UIApplication on responder chain"); return app }
            current = r.next
        }
        let shared = NSSelectorFromString("sharedApplication")
        if UIApplication.responds(to: shared),
            let app = UIApplication.perform(shared)?.takeUnretainedValue() as? UIApplication
        {
            log.debug("found UIApplication via sharedApplication")
            return app
        }
        return nil
    }

    private final class OnceGate: Sendable {
        private let continuation: Mutex<CheckedContinuation<Outcome, Never>?>
        init(_ continuation: CheckedContinuation<Outcome, Never>) { self.continuation = Mutex(continuation) }
        func resume(_ outcome: Outcome) {
            continuation.withLock { $0.take() }?.resume(returning: outcome)
        }
    }
}
