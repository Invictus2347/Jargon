import SwiftUI
import JargonCore

/// Entry view. Reads everything from `DictationSession`; the screens never keep their own copy of session state.
struct RootView: View {
    private enum Destination: Hashable { case home, modes, mappings, settings }

    @Environment(DictationSession.self) private var session
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var selection: Destination = .home
    @State private var setupDeferred = false
    @State private var showingSetup = false

    private var needsFirstRun: Bool { !session.settings.onboardingComplete && !setupDeferred }

    var body: some View {
        TabView(selection: $selection) {
            Tab("Home", systemImage: "waveform", value: Destination.home) { HomeView(openSetup: { showingSetup = true }) }
            Tab("Modes", systemImage: "slider.horizontal.3", value: Destination.modes) { ModesView() }
            Tab("Mappings", systemImage: "arrow.left.arrow.right", value: Destination.mappings) { MappingsView() }
            Tab("Settings", systemImage: "gearshape", value: Destination.settings) { SettingsView() }
        }
        .tint(Forest.accent)
        .overlay(alignment: .top) { noticeBanner }
        .animation(reduceMotion ? nil : .snappy(duration: 0.25), value: session.notice)
        .fullScreenCover(isPresented: setupPresented) {
            NavigationStack {
                SetupView(presentation: .firstRun) { completed in
                    if completed { session.updateSettings { $0.onboardingComplete = true } }
                    showingSetup = false
                    setupDeferred = true
                }
            }
            .tint(Forest.accent)
        }
    }

    private var setupPresented: Binding<Bool> {
        Binding(
            get: { needsFirstRun || showingSetup },
            set: { if !$0 { showingSetup = false; setupDeferred = true } })
    }

    @ViewBuilder private var noticeBanner: some View {
        if let notice = session.notice {
            Text(notice)
                .font(.subheadline.weight(.medium))
                .foregroundStyle(Forest.text)
                .padding(.horizontal, Space.s4).padding(.vertical, Space.s3)
                .background(.regularMaterial, in: Capsule())
                .overlay(Capsule().strokeBorder(Forest.separator, lineWidth: 0.5))
                .padding(.top, Space.s2)
                .transition(reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
                .accessibilityAddTraits(.isStaticText)
                .task(id: notice) {
                    try? await Task.sleep(for: .seconds(3))
                    session.dismissNotice()
                }
        }
    }
}
