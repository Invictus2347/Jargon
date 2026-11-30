import SwiftUI
import JargonCore

/// Covers the keys with plain instructions when dictation cannot start. Typing is one tap away.
struct GuidanceCard: View {
    let kind: FlowClient.Guidance
    let onOpenSettings: () -> Void
    let onClose: () -> Void
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title).font(.system(size: 17, weight: .semibold))
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(steps.enumerated()), id: \.offset) { index, step in
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text("\(index + 1)")
                            .font(.system(size: 12, weight: .bold))
                            .foregroundStyle(JargonTheme.chalk)
                            .frame(width: 20, height: 20)
                            .background(Circle().fill(JargonTheme.forest))
                        Text(step).font(.system(size: 14.5))
                    }
                }
            }
            Text(footnote).font(.system(size: 12)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            HStack(spacing: 10) {
                if kind == .fullAccess {
                    Button(action: onOpenSettings) { Text("Open Settings").frame(maxWidth: .infinity) }
                        .buttonStyle(CardButton(prominent: true))
                }
                Button(action: onClose) { Text(kind == .fullAccess ? "Keep typing" : "Close").frame(maxWidth: .infinity) }
                    .buttonStyle(CardButton(prominent: kind != .fullAccess))
            }
        }
        .foregroundStyle(.primary)
        .padding(14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(.regularMaterial)
        .background(scheme == .dark ? Color.black.opacity(0.5) : Color.white.opacity(0.6))
        .transition(.opacity)
        // The card covers the keys: VoiceOver must not walk through the hidden keyboard behind it.
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }

    private var title: String {
        switch kind {
        case .fullAccess: "Turn on Full Access to dictate"
        case .openFailed: "Open Jargon to start a session"
        }
    }

    private var steps: [String] {
        switch kind {
        case .fullAccess:
            ["Settings > General > Keyboard > Keyboards", "Tap Jargon", "Turn on Allow Full Access"]
        case .openFailed:
            ["Open the Jargon app", "Tap Start session", "Swipe back to this app"]
        }
    }

    private var footnote: String {
        switch kind {
        case .fullAccess:
            "Full Access only lets the keyboard talk to the Jargon app on this iPhone. Typing works without it."
        case .openFailed:
            "The keyboard can't record. The Jargon app listens while a session is running."
        }
    }
}

private struct CardButton: ButtonStyle {
    let prominent: Bool
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 15, weight: .semibold))
            .foregroundStyle(prominent ? JargonTheme.chalk : Color.primary)
            .frame(height: 38)
            .background(
                Capsule().fill(prominent ? JargonTheme.forest : Color.primary.opacity(0.12))
            )
            .opacity(configuration.isPressed ? 0.7 : 1)
    }
}
