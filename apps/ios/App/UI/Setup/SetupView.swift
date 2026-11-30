import SwiftUI
import JargonCore

/// First run and Settings > Setup health. Each step reports only what the OS, the speech engine or the keyboard has told us.
struct SetupView: View {
    enum Presentation { case firstRun, health }

    @Environment(DictationSession.self) private var session
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var model = SetupModel()

    let presentation: Presentation
    /// `true` when the user finished with access granted and the speech model ready; `false` for "Finish later".
    var finish: (_ completed: Bool) -> Void = { _ in }

    /// The session has heard from the keyboard at least once. Only then do we know it is added and has Full Access.
    private var keyboardSeen: Bool { session.keyboardLastSeenAt != nil }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.s5) {
                if presentation == .firstRun { header }
                accessStep
                speechStep
                keyboardStep
                fullAccessStep
                connectionStep
                shortcutsStep
                if presentation == .firstRun { footer }
            }
            .padding(.horizontal, Space.s4)
            .padding(.top, Space.s2)
            .padding(.bottom, Space.s7)
        }
        .background(Forest.bg)
        .navigationTitle("Set up Jargon")
        .navigationBarTitleDisplayMode(dynamicTypeSize.isAccessibilitySize ? .inline : .large)
        .task { await model.refresh(using: session) }
        .onChange(of: scenePhase) { _, phase in
            if phase == .active { Task { await model.refresh(using: session) } }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: Space.s2) {
            Text("A few things, once. The keyboard is the one iOS makes you do by hand, so it gets exact steps.")
                .font(.body).foregroundStyle(Forest.textSecondary)
        }
    }

    // MARK: Steps

    private var accessStep: some View {
        let done = model.accessGranted
        let denied = model.microphone == .denied || model.speechRecognition == .denied
        return StepCard(number: 1, title: "Microphone and speech", state: done ? .done : (denied ? .attention : .todo)) {
            Text(
                "Speech is recognized on this iPhone by Apple's on-device engine, and audio isn't saved. The iOS speech prompt uses Apple's generic wording about sending data to Apple; Jargon sends no audio anywhere."
            )
            VStack(alignment: .leading, spacing: Space.s2) {
                AccessRow(label: "Microphone", access: model.microphone)
                AccessRow(label: "Speech recognition", access: model.speechRecognition)
            }
            if denied {
                InlineNote(text: "Access was turned off. Turn it back on in Settings to dictate.", tone: .caution)
                Button("Open Settings") { openSettings() }.buttonStyle(.forest(.secondary))
            } else if !done {
                Button("Allow access") { Task { await model.requestAccess(using: session) } }.buttonStyle(.forest)
            }
        }
    }

    private var speechStep: some View {
        let needsPermission = model.speechRecognition != .granted
        let state: StepState = model.speechReady ? .done : ((needsPermission || unavailableReason == nil) ? .todo : .attention)
        return StepCard(number: 2, title: "Speech on this iPhone", state: state) {
            if needsPermission && !model.speechReady {
                Text("Allow speech recognition first.")
            } else {
                switch model.transcriber {
                case .ready:
                    Text("The on-device speech model is installed. Dictation works without a connection.")
                case .needsAssets:
                    Text("Jargon needs Apple's on-device speech model for your language. It downloads once and stays on this iPhone.")
                    if let progress = model.installProgress {
                        ProgressView(value: progress) { Text("Downloading") }
                            .progressViewStyle(.linear).tint(Forest.accent)
                            .accessibilityValue("\(Int(progress * 100)) percent")
                    } else {
                        Button("Download speech model") { Task { await model.installAssets(using: session) } }.buttonStyle(.forest)
                    }
                    if let error = model.installError { InlineNote(text: error, tone: .danger) }
                case .unavailable(let reason):
                    InlineNote(text: reason, tone: .caution)
                case nil:
                    Text("Checking…").foregroundStyle(Forest.textTertiary)
                }
            }
        }
    }

    private var unavailableReason: String? {
        if case .unavailable(let reason) = model.transcriber { reason } else { nil }
    }

    private var keyboardStep: some View {
        StepCard(number: 3, title: "Add the Jargon keyboard", state: keyboardSeen ? .done : .todo) {
            Text("iOS only lets you add a keyboard yourself. Jargon can't check this for you, so it counts as working once the keyboard talks to the app.")
            VStack(alignment: .leading, spacing: Space.s3) {
                PathLine(index: 1, text: "Tap **Open Settings** below.")
                PathLine(index: 2, text: "Tap **Keyboards**, then turn on **Jargon**.")
                PathLine(index: 3, text: "Or go to **Settings › General › Keyboard › Keyboards › Add New Keyboard… › Jargon**.")
            }
            Button("Open Settings") { openSettings() }.buttonStyle(.forest)
        }
    }

    private var fullAccessStep: some View {
        StepCard(number: 4, title: "Allow Full Access", state: keyboardSeen ? .done : .todo) {
            Text(
                "The microphone lives in the Jargon app, not the keyboard. Full Access lets the keyboard pass your \"start\" and the finished text to the app on this iPhone. Without it, typing works but dictation can't."
            )
            DisclosureGroup {
                VStack(alignment: .leading, spacing: Space.s2) {
                    Text("Apple shows a warning for every keyboard that asks for Full Access, because it lets a keyboard use the network.")
                    Text(
                        "Jargon's keyboard has no microphone and holds no models. It sends nothing over the internet. It only exchanges commands and results with Jargon through a shared folder on this iPhone."
                    )
                    Text("Text around your cursor is passed to the app only if you turn that on in Settings › Privacy.")
                }
                .font(.footnote).foregroundStyle(Forest.textSecondary)
                .padding(.top, Space.s2)
            } label: {
                Text("What this does and doesn't allow").font(.subheadline.weight(.semibold))
            }
            .tint(Forest.accentSoftText)
            PathLine(index: nil, text: "In **Settings › Jargon › Keyboards**, turn on **Allow Full Access** and confirm.")
        }
    }

    private var connectionStep: some View {
        StepCard(number: 5, title: "Check the connection", state: keyboardSeen ? .done : .todo) {
            if keyboardSeen {
                Text("The Jargon keyboard has talked to this app\(lastSeenText). The keyboard, Full Access and the session are working.")
            } else {
                Text(
                    "Not seen yet. Open any app, switch to Jargon with the globe key and tap the mic. The first tap opens Jargon to start a session. This screen updates when the keyboard checks in."
                )
            }
        }
    }

    private var lastSeenText: String {
        guard let seen = session.keyboardLastSeenAt else { return "" }
        return " (last " + seen.formatted(.relative(presentation: .named)) + ")"
    }

    private var shortcutsStep: some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                Eyebrow("Other ways to start")
                PathLine(index: nil, text: "**Action Button:** Settings › Action Button › Shortcut › choose **Start Dictation**.")
                PathLine(index: nil, text: "**Control Center:** swipe down, tap **+** at the top left, **Add a Control**, choose **Jargon**.")
            }
        }
    }

    private var footer: some View {
        VStack(spacing: Space.s2) {
            let ready = model.accessGranted && model.speechReady
            Button(ready ? "Done for now" : "Finish later") { finish(ready) }
                .buttonStyle(.forest(ready ? .primary : .secondary))
            if !ready {
                Text("You can come back from Settings › Setup at any time.")
                    .font(.footnote).foregroundStyle(Forest.textTertiary)
            }
        }
        .padding(.top, Space.s2)
    }

    private func openSettings() {
        if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
    }
}

// MARK: Pieces

enum StepState { case todo, done, attention }

struct StepCard<Content: View>: View {
    let number: Int
    let title: String
    let state: StepState
    @ViewBuilder var content: Content
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                (dynamicTypeSize.isAccessibilitySize
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.s2)) : AnyLayout(HStackLayout(spacing: Space.s3))) {
                        badge
                        Text(title).font(.headline).foregroundStyle(Forest.text)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                    .accessibilityLabel("Step \(number), \(title), \(stateLabel)")
                VStack(alignment: .leading, spacing: Space.s3) { content }
                    .font(.subheadline).foregroundStyle(Forest.textSecondary)
            }
        }
    }

    private var stateLabel: String {
        switch state {
        case .todo: "not done";
        case .done: "done";
        case .attention: "needs attention"
        }
    }

    @ViewBuilder private var badge: some View {
        switch state {
        case .done:
            Image(systemName: "checkmark.circle.fill").font(.title2).foregroundStyle(Forest.positive)
        case .attention:
            Image(systemName: "exclamationmark.circle.fill").font(.title2).foregroundStyle(Forest.caution)
        case .todo:
            Text("\(number)").font(.footnote.weight(.bold)).foregroundStyle(Forest.accentSoftText)
                .frame(width: 24, height: 24).background(Forest.accentSoft, in: Circle())
        }
    }
}

private struct AccessRow: View {
    let label: String
    let access: SetupModel.Access
    var body: some View {
        HStack {
            Text(label).foregroundStyle(Forest.textBody)
            Spacer()
            switch access {
            case .granted: StatusChip(text: "Allowed", tone: .positive)
            case .denied: StatusChip(text: "Off", tone: .caution)
            case .undetermined: StatusChip(text: "Not asked yet")
            }
        }
        .accessibilityElement(children: .combine)
    }
}

private struct PathLine: View {
    let index: Int?
    let text: LocalizedStringKey
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s3) {
            if let index {
                Text("\(index)").font(.footnote.weight(.semibold).monospacedDigit())
                    .foregroundStyle(Forest.textTertiary).frame(width: 14, alignment: .trailing)
            }
            Text(text).font(.subheadline).foregroundStyle(Forest.textBody)
        }
    }
}
