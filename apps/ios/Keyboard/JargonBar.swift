import SwiftUI
import JargonCore

/// The Jargon strip above the keys: mode picker, speech-line pill, big mic.
struct JargonBar: View {
    let flow: FlowClient

    var body: some View {
        HStack(spacing: 8) {
            ModePicker(flow: flow)
            if flow.showsAutoPrompt {
                AutoPromptButton(flow: flow)
            } else {
                SpeechLinePill(presentation: flow.presentation, mode: flow.mode, onTap: { flow.dismissNotice() })
            }
            MicButton(flow: flow)
        }
        .padding(.horizontal, 8)
        .frame(maxHeight: .infinity)
    }
}

struct ModePicker: View {
    let flow: FlowClient
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let dark = scheme == .dark
        HStack(spacing: 0) {
            ForEach(JargonMode.allCases) { mode in
                let selected = flow.mode == mode
                Button {
                    guard flow.modePickerEnabled else { return }
                    flow.mode = mode
                    flow.host?.feedback(.modifier)
                } label: {
                    HStack(spacing: 4) {
                        Circle()
                            .fill(dotColor(mode, dark: dark))
                            .frame(width: 6, height: 6)
                            .opacity(selected ? 1 : 0)
                            .frame(width: selected ? 6 : 0)
                        Text(mode.title)
                            .font(.system(size: 12.5, weight: selected ? .semibold : .regular))
                            .lineLimit(1)
                            .fixedSize()
                    }
                    .foregroundStyle(selected ? Color.primary : Color.secondary)
                    .padding(.horizontal, 7)
                    .frame(height: 32)
                    .background {
                        if selected {
                            Capsule().fill(dark ? Color.white.opacity(0.22) : Color.white)
                                .shadow(color: .black.opacity(dark ? 0.3 : 0.15), radius: 1, y: 0.5)
                        }
                    }
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(mode.title) mode")
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(2)
        .background(Capsule().fill(dark ? Color.white.opacity(0.12) : Color.black.opacity(0.07)))
        .opacity(flow.modePickerEnabled ? 1 : 0.5)
        .disabled(!flow.modePickerEnabled)
        .animation(.easeOut(duration: 0.15), value: flow.mode)
    }

    private func dotColor(_ mode: JargonMode, dark: Bool) -> Color {
        mode == .plain ? (dark ? .white : .black.opacity(0.7)) : JargonTheme.line(for: mode)
    }
}

struct MicButton: View {
    let flow: FlowClient
    @Environment(\.colorScheme) private var scheme
    @State private var pressing = false

    var body: some View {
        let p = flow.presentation
        ZStack {
            Circle().fill(fill(p))
            Circle().strokeBorder(JargonTheme.sage.opacity(scheme == .dark ? 0.55 : 0), lineWidth: 1.5)
            if case .recording = p {
                Circle().strokeBorder(JargonTheme.line(for: flow.mode).opacity(0.9), lineWidth: 2.5)
            }
            icon(p)
        }
        .frame(width: 46, height: 46)
        .scaleEffect(pressing ? 0.92 : 1)
        .animation(.easeOut(duration: 0.08), value: pressing)
        .frame(width: 50, height: 50)
        .contentShape(Circle())
        .opacity(flow.micEnabled ? 1 : 0.75)
        // Tap and hold are exclusive: a hold cancels our own utterance and its release is not a tap.
        .onTapGesture { if flow.micEnabled { flow.micTapped() } }
        .onLongPressGesture(
            minimumDuration: 0.7, maximumDistance: 30, perform: { longPress(p) },
            onPressingChanged: { pressing = $0 }
        )
        .accessibilityElement()
        .accessibilityLabel(MicPress.spokenLabel(for: p))
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { if flow.micEnabled { flow.micTapped() } }
        .accessibilityAction(named: "Cancel dictation") {
            if MicPress.forLongPress(presentation: p, micEnabled: flow.micEnabled) == .cancel { flow.micLongPressed() }
        }
        .animation(.easeOut(duration: 0.15), value: p)
    }

    /// The hold recognizer swallows the tap, so a slow press with nothing of ours in flight must still start.
    private func longPress(_ p: FlowClient.Presentation) {
        switch MicPress.forLongPress(presentation: p, micEnabled: flow.micEnabled) {
        case .cancel: flow.micLongPressed()
        case .tap: flow.micTapped()
        case .ignore: break
        }
    }

    private func fill(_ p: FlowClient.Presentation) -> Color {
        switch p {
        case .inserted: JargonTheme.inserted
        default: JargonTheme.forest
        }
    }

    @ViewBuilder private func icon(_ p: FlowClient.Presentation) -> some View {
        switch p {
        case .recording:
            Image(systemName: "stop.fill").font(.system(size: 17, weight: .bold)).foregroundStyle(JargonTheme.chalk)
        case .starting, .transcribing, .composing, .opening:
            ProgressView().tint(JargonTheme.chalk)
        case .inserted:
            Image(systemName: "checkmark").font(.system(size: 19, weight: .bold)).foregroundStyle(.white)
        default:
            Image(systemName: "mic.fill").font(.system(size: 20)).foregroundStyle(JargonTheme.chalk)
        }
    }

}

/// What a press on the mic means. Pure so the rule can be tested without a view.
enum MicPress: Equatable {
    case tap, cancel, ignore

    /// A hold of 0.7 s or more. While one of our own utterances is in flight it cancels that utterance. With
    /// nothing in flight it is a slow tap (the long-press recognizer has already consumed the tap), so it must
    /// still do what a tap does or the user's press silently does nothing.
    static func forLongPress(presentation: FlowClient.Presentation, micEnabled: Bool) -> MicPress {
        switch presentation {
        case .starting, .recording, .transcribing, .composing, .autoPrompting: .cancel
        default: micEnabled ? .tap : .ignore
        }
    }

    /// VoiceOver label that follows the actual state, so a busy mic is never announced as ready to start.
    static func spokenLabel(for p: FlowClient.Presentation) -> String {
        switch p {
        case .recording: "Stop dictation"
        case .noFullAccess: "Dictation needs Full Access"
        case .offline: "Start dictation. Opens Jargon first."
        case .opening: "Opening Jargon"
        case .starting: "Starting dictation"
        case .transcribing: "Transcribing. Dictation in progress"
        case .composing: "Writing. Dictation in progress"
        case .autoPrompting: "Auto Prompt in progress"
        case .busyElsewhere: "Jargon is busy"
        case .inserted: "Text inserted"
        case .ready, .notice: "Start dictation"
        }
    }
}

/// Shown while the host field has a selection: rewrites it into a prompt with the Prompt pipeline in the app
/// and replaces the selection only when that worked.
struct AutoPromptButton: View {
    let flow: FlowClient

    var body: some View {
        Button {
            flow.autoPromptTapped()
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "wand.and.sparkles").font(.system(size: 13, weight: .semibold))
                Text("Auto Prompt").font(.system(size: 13.5, weight: .semibold)).lineLimit(1)
            }
            .foregroundStyle(.white)
            .frame(maxWidth: .infinity)
            .frame(height: 40)
            .background(Capsule().fill(JargonTheme.line(for: .prompt)))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Auto Prompt")
        .accessibilityHint("Rewrites the selected text into a prompt and replaces the selection.")
    }
}
