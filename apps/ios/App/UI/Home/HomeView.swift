import SwiftUI
import JargonCore

struct HomeView: View {
    @Environment(DictationSession.self) private var session
    var openSetup: () -> Void
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    @ViewBuilder private var setupPrompt: some View {
        if !session.settings.onboardingComplete || session.keyboardLastSeenAt == nil {
            SetupPrompt(keyboardOnly: session.settings.onboardingComplete, action: openSetup)
        }
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: Space.s5) {
                    // At accessibility sizes the setup card is tall; the session action comes first.
                    if !dynamicTypeSize.isAccessibilitySize { setupPrompt }
                    SessionCard()
                    if dynamicTypeSize.isAccessibilitySize { setupPrompt }
                    ModeCard()
                    AutoPromptEntryCard()
                    // lastResult outlives the 30 s ready hold and keyboard consumption.
                    if let result = session.lastResult {
                        ResultCard(result: result)
                    }
                }
                .padding(.horizontal, Space.s4)
                .padding(.top, Space.s2)
                .padding(.bottom, Space.s7)
            }
            .background(Forest.bg)
            .navigationTitle("Jargon")
        }
    }
}

private struct SetupPrompt: View {
    var keyboardOnly: Bool
    var action: () -> Void
    var body: some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                Text("Finish setting up").font(.headline).foregroundStyle(Forest.text)
                Text(
                    keyboardOnly
                        ? "Jargon hasn't heard from its keyboard yet. Add it, turn on Full Access, and tap its mic once."
                        : "Allow the microphone, get the speech model, and add the keyboard. It takes about two minutes."
                )
                .font(.subheadline).foregroundStyle(Forest.textSecondary)
                Button("Continue setup", action: action).buttonStyle(.forest(.secondary))
            }
        }
    }
}

// MARK: Session

struct SessionCard: View {
    @Environment(DictationSession.self) private var session
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var levels: [Float] = []

    private var state: FlowState { session.state }

    var body: some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s4) {
                HStack {
                    Eyebrow("Session")
                    Spacer()
                    chip
                }
                content
                if let fault = state.fault, state.phase != .failed {
                    InlineNote(text: fault, tone: .caution)
                }
            }
            .animation(reduceMotion ? nil : .snappy(duration: 0.25), value: state.phase)
        }
        .onChange(of: state.revision) { _, _ in trackLevel() }
        .onChange(of: state.phase) { _, phase in
            if phase == .armed || phase == .idle { levels.removeAll() }
        }
    }

    private func trackLevel() {
        guard state.phase == .recording else { return }
        levels.append(state.level)
        if levels.count > 120 { levels.removeFirst(levels.count - 120) }
    }

    // MARK: Chip

    @ViewBuilder private var chip: some View {
        switch state.phase {
        case .idle: StatusChip(text: "Off")
        case .armed: StatusChip(text: "Armed", tone: .accent, dot: Forest.positive)
        case .recording:
            StatusChip(
                text: "Listening", tone: .accent,
                dot: JargonTheme.line(for: state.mode) == JargonTheme.line(for: .plain) ? Forest.textSecondary : JargonTheme.line(for: state.mode))
        case .transcribing: StatusChip(text: "Transcribing", tone: .accent)
        case .composing: StatusChip(text: "Rewriting", tone: .accent)
        case .ready: StatusChip(text: "Done", tone: .positive)
        case .failed: StatusChip(text: "Problem", tone: .danger)
        }
    }

    // MARK: Body by phase

    @ViewBuilder private var content: some View {
        switch state.phase {
        case .idle: idle
        case .armed: armed
        case .recording: recording
        case .transcribing, .composing: working
        case .ready: ready
        case .failed: failed
        }
    }

    /// At accessibility sizes the explanation can fill the screen, so the action goes first.
    private var actionsFirst: Bool { dynamicTypeSize.isAccessibilitySize }

    private var startButton: some View {
        Button(session.isArming ? "Starting…" : "Start session") { Task { await session.arm() } }
            .buttonStyle(.forest)
            .disabled(session.isArming)
    }

    private var idle: some View {
        VStack(alignment: .leading, spacing: Space.s4) {
            if actionsFirst { startButton }
            VStack(alignment: .leading, spacing: Space.s2) {
                Text("Dictate in any app").font(.title2.weight(.semibold)).foregroundStyle(Forest.text)
                Text("Start a session, then swipe back to the app you were typing in and tap the mic on the Jargon keyboard.")
                    .font(.subheadline).foregroundStyle(Forest.textSecondary)
            }
            if !actionsFirst { startButton }
            Text("iPhone shows an orange dot while the microphone is on. Audio is never stored.")
                .font(.footnote).foregroundStyle(Forest.textTertiary)
        }
    }

    private var armedActions: some View {
        VStack(spacing: Space.s2) {
            Button("Dictate here") { Task { await session.start(mode: session.settings.defaultMode) } }
                .buttonStyle(.forest)
            Button("End session") { session.end() }
                .buttonStyle(.forest(.quiet))
        }
    }

    private var armed: some View {
        VStack(alignment: .leading, spacing: Space.s4) {
            if actionsFirst { armedActions }
            VStack(alignment: .leading, spacing: Space.s2) {
                Text("Swipe back, then tap the mic").font(.title2.weight(.semibold)).foregroundStyle(Forest.text)
                Text("Use the back arrow at the top left of the screen to return to your app. Nothing is recorded until you tap the mic.")
                    .font(.subheadline).foregroundStyle(Forest.textSecondary)
            }
            SpeechLines(mode: state.mode, phase: .armed, levels: [])
            Countdown(until: state.armedUntil)
            if !actionsFirst { armedActions }
        }
    }

    private var recording: some View {
        VStack(alignment: .leading, spacing: Space.s4) {
            SpeechLines(mode: state.mode, phase: .recording, levels: levels)
            Text(partial)
                .font(.title3).foregroundStyle(state.partialText == nil ? Forest.textTertiary : Forest.text)
                .frame(maxWidth: .infinity, alignment: .leading)
                .animation(nil, value: state.partialText)
            VStack(spacing: Space.s2) {
                Button("Stop") { Task { await session.stop() } }.buttonStyle(.forest)
                Button("Cancel") { session.cancel() }.buttonStyle(.forest(.quiet))
            }
        }
    }

    private var partial: String { state.partialText ?? "Listening…" }

    private var working: some View {
        VStack(alignment: .leading, spacing: Space.s4) {
            SpeechLines(mode: state.mode, phase: state.phase, levels: levels)
            HStack(spacing: Space.s3) {
                ProgressView()
                Text(state.phase == .transcribing ? "Turning speech into text on this iPhone" : "Rewriting your \(state.mode.title.lowercased())")
                    .font(.subheadline).foregroundStyle(Forest.textSecondary)
            }
            if let partial = state.partialText {
                Text(partial).font(.callout).foregroundStyle(Forest.textBody)
            }
            Button("Cancel") { session.cancel() }.buttonStyle(.forest(.quiet))
        }
    }

    private var ready: some View {
        VStack(alignment: .leading, spacing: Space.s4) {
            SpeechLines(mode: state.mode, phase: .ready, levels: levels)
            VStack(spacing: Space.s2) {
                Button("Dictate again") { Task { await session.start(mode: session.settings.defaultMode) } }
                    .buttonStyle(.forest(.secondary))
                Button("End session") { session.end() }.buttonStyle(.forest(.quiet))
            }
        }
    }

    private var failed: some View {
        VStack(alignment: .leading, spacing: Space.s4) {
            InlineNote(text: state.fault ?? "Something went wrong. Try again.", tone: .danger)
            VStack(spacing: Space.s2) {
                Button(session.isArming ? "Starting…" : "Try again") {
                    // Still armed after a failure: start a new utterance. Idle: arm first.
                    Task { state.phase == .idle ? await session.arm() : await session.start(mode: state.mode) }
                }
                .buttonStyle(.forest).disabled(session.isArming)
                Button("End session") { session.end() }.buttonStyle(.forest(.quiet))
            }
        }
    }
}

/// Counts down to the session's reported end. Shows nothing when the session did not report one.
private struct Countdown: View {
    let until: Date?
    var body: some View {
        if let until {
            TimelineView(.periodic(from: .now, by: 1)) { context in
                let remaining = max(0, Int(until.timeIntervalSince(context.date)))
                HStack(spacing: Space.s2) {
                    Image(systemName: "timer").accessibilityHidden(true)
                    Text(remaining == 0 ? "Session ending" : "Ends in \(remaining / 60):\(String(format: "%02d", remaining % 60)) if unused")
                        .monospacedDigit()
                }
                .font(.footnote).foregroundStyle(Forest.textSecondary)
                .accessibilityElement(children: .combine)
            }
        }
    }
}

// MARK: Mode

struct ModeCard: View {
    @Environment(DictationSession.self) private var session
    @State private var statuses = ProviderStatusModel()

    var body: some View {
        let mode = session.settings.defaultMode
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                Eyebrow("Mode")
                Picker("Mode", selection: session.binding(\.defaultMode)) {
                    ForEach(JargonMode.allCases) { Text($0.title).tag($0) }
                }
                .pickerStyle(.segmented)
                Text(mode.blurb).font(.subheadline).foregroundStyle(Forest.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                if mode.usesProvider { providerLine(for: mode) }
            }
        }
        .task(id: session.settings) { await statuses.refresh(using: session) }
    }

    @ViewBuilder private func providerLine(for mode: JargonMode) -> some View {
        let provider = mode == .prompt ? session.settings.promptProvider : session.settings.commandProvider
        HStack(spacing: Space.s2) {
            ModeDot(mode: mode)
            Text("Uses \(provider.title)").font(.footnote.weight(.medium)).foregroundStyle(Forest.text)
            Spacer()
            if let status = statuses.status[provider] {
                StatusChip(text: status.summary, tone: status.isReady ? .positive : .caution)
            }
        }
    }
}

// MARK: Result

struct ResultCard: View {
    let result: FlowResult
    @Environment(DictationSession.self) private var session
    @State private var copied = false
    @State private var showOriginal = false

    var body: some View {
        ForestCard {
            VStack(alignment: .leading, spacing: Space.s3) {
                HStack {
                    Eyebrow("Last result")
                    Spacer()
                    HStack(spacing: 6) {
                        ModeDot(mode: result.mode); Text(result.mode.title).font(.footnote.weight(.semibold)).foregroundStyle(Forest.textSecondary)
                    }
                }
                Text(result.text).font(.body).foregroundStyle(Forest.text).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let reason = result.fallbackReason {
                    InlineNote(text: "Rewrite failed, kept your words.\n\(reason)", tone: .caution)
                }
                if result.original != result.text {
                    DisclosureGroup("Original", isExpanded: $showOriginal) {
                        Text(result.original).font(.callout).foregroundStyle(Forest.textSecondary)
                            .frame(maxWidth: .infinity, alignment: .leading).padding(.top, Space.s1)
                    }
                    .font(.subheadline).tint(Forest.textSecondary)
                }
                HStack(spacing: Space.s3) {
                    Button {
                        copy()
                    } label: {
                        Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc")
                    }.buttonStyle(.forest(.secondary))
                    ShareLink(item: result.text) { Label("Share", systemImage: "square.and.arrow.up") }
                        .buttonStyle(.forest(.secondary))
                }
            }
        }
        .onChange(of: result.id) { _, _ in
            copied = false; showOriginal = false
        }
    }

    private func copy() {
        session.copyToPasteboard(result.text)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(2)); copied = false
        }
    }
}
