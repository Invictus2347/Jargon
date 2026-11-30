import Foundation
import JargonCore

/// Hands a route from an App Intent to the running `DictationSession`.
///
/// The session attaches a handler at launch. If an intent runs before that (cold start), the route is kept in
/// the App Group for a short time and delivered when the handler attaches or the app becomes active.
/// Compiled into the app and the widget extension; it knows nothing about the session itself.
@MainActor
final class IntentRouter {
    static let shared = IntentRouter()
    /// Posted (Darwin) when a route is parked, so a running app drains it even if its scene is already active.
    nonisolated static let parkedNotification = "com.jargon.ios.flow.intent"
    private static let key = "pendingIntentRoute"
    private static let maxAge: TimeInterval = 30

    private var handler: (@MainActor (FlowRoute) -> Void)?
    var hasHandler: Bool { handler != nil }

    private var defaults: UserDefaults? { UserDefaults(suiteName: FlowIPC.appGroup) }

    func attach(_ handler: @escaping @MainActor (FlowRoute) -> Void) {
        self.handler = handler
        drainPending()
    }

    /// Delivers now when the session is alive in this process, otherwise parks the route.
    func submit(_ route: FlowRoute) {
        if let handler { handler(route); return }
        defaults?.set(["url": FlowIPC.url(route).absoluteString, "at": Date().timeIntervalSince1970], forKey: Self.key)
        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(),
            CFNotificationName(Self.parkedNotification as CFString), nil, nil, true)
    }

    /// Delivers a parked route if it is still fresh. Called when a handler attaches and when the scene turns active.
    func drainPending() {
        guard let handler, let defaults, let item = defaults.dictionary(forKey: Self.key) else { return }
        defaults.removeObject(forKey: Self.key)
        guard let urlString = item["url"] as? String, let at = item["at"] as? TimeInterval,
            Date().timeIntervalSince1970 - at <= Self.maxAge,
            let url = URL(string: urlString), let route = FlowRoute(url: url)
        else { return }
        handler(route)
    }
}
