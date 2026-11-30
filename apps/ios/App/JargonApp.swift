import SwiftUI
import JargonCore

@main
struct JargonApp: App {
    @Environment(\.scenePhase) private var scenePhase
    /// One session per process; also the target of App Intents (see `DictationSession.shared`).
    @State private var session = DictationSession.shared

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(session)
                .onOpenURL { url in if let route = FlowRoute(url: url) { session.handle(route) } }
        }
        .onChange(of: scenePhase) { _, phase in session.scenePhaseChanged(phase) }
    }
}
