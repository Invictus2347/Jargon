import SwiftUI
import JargonCore

// MARK: Surfaces

struct ForestCard<Content: View>: View {
    var padding: CGFloat = Space.s5
    @ViewBuilder var content: Content
    var body: some View {
        content
            .padding(padding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Forest.surface, in: RoundedRectangle(cornerRadius: Radius.xl, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Radius.xl, style: .continuous).strokeBorder(Forest.separator, lineWidth: 0.5))
            .shadow(color: Forest.shadow, radius: 8, y: 2)
    }
}

extension View {
    /// Grouped list on the Forest background.
    func forestList() -> some View {
        self.scrollContentBackground(.hidden)
            .background(Forest.bg)
            .tint(Forest.switchOn)
    }
    func forestRow() -> some View { self.listRowBackground(Forest.surface) }
}

struct Eyebrow: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text.uppercased())
            .font(.caption.weight(.semibold))
            .tracking(0.8)
            .foregroundStyle(Forest.textTertiary)
    }
}

// MARK: Buttons

struct ForestButtonStyle: ButtonStyle {
    enum Kind { case primary, secondary, quiet, destructive }
    var kind: Kind = .primary
    @Environment(\.isEnabled) private var isEnabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.body.weight(.semibold))
            .frame(maxWidth: kind == .quiet ? nil : .infinity, minHeight: 28)
            .padding(.vertical, kind == .quiet ? 6 : 12)
            .padding(.horizontal, kind == .quiet ? 8 : Space.s4)
            .foregroundStyle(foreground)
            .background(background, in: Capsule())
            .opacity(isEnabled ? (configuration.isPressed ? 0.85 : 1) : 0.4)
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.easeOut(duration: 0.14), value: configuration.isPressed)
            .contentShape(Capsule())
    }
    private var foreground: Color {
        switch kind {
        case .primary: Forest.onAccent
        case .secondary: Forest.accentSoftText
        case .quiet: Forest.textSecondary
        case .destructive: Forest.danger
        }
    }
    private var background: Color {
        switch kind {
        case .primary: Forest.accent
        case .secondary: Forest.accentSoft
        case .quiet: .clear
        case .destructive: Forest.dangerSoft
        }
    }
}

extension ButtonStyle where Self == ForestButtonStyle {
    static var forest: ForestButtonStyle { .init() }
    static func forest(_ kind: ForestButtonStyle.Kind) -> ForestButtonStyle { .init(kind: kind) }
}

// MARK: Chips and status

struct StatusChip: View {
    enum Tone { case neutral, positive, caution, danger, accent }
    let text: String
    var tone: Tone = .neutral
    var dot: Color? = nil

    var body: some View {
        HStack(spacing: 6) {
            if let dot { Circle().fill(dot).frame(width: 7, height: 7) }
            Text(text).font(.footnote.weight(.semibold))
        }
        .padding(.horizontal, 10).padding(.vertical, 5)
        .foregroundStyle(fg)
        .background(bg, in: Capsule())
    }
    private var fg: Color {
        switch tone {
        case .neutral: Forest.textSecondary
        case .positive: Forest.positive
        case .caution: Forest.caution
        case .danger: Forest.danger
        case .accent: Forest.accentSoftText
        }
    }
    private var bg: Color {
        switch tone {
        case .neutral: Forest.sunken
        case .positive: Forest.positiveSoft
        case .caution: Forest.cautionSoft
        case .danger: Forest.dangerSoft
        case .accent: Forest.accentSoft
        }
    }
}

/// An inline notice row: caution or danger copy attached to a card.
struct InlineNote: View {
    enum Tone { case caution, danger, info }
    let text: String
    var tone: Tone = .caution
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: Space.s2) {
            Image(systemName: tone == .info ? "info.circle" : "exclamationmark.triangle")
                .font(.footnote.weight(.semibold))
                .accessibilityHidden(true)
            Text(text).font(.footnote).fixedSize(horizontal: false, vertical: true)
        }
        .padding(Space.s3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .foregroundStyle(fg)
        .background(bg, in: RoundedRectangle(cornerRadius: Radius.lg, style: .continuous))
    }
    private var fg: Color {
        switch tone {
        case .caution: Forest.caution;
        case .danger: Forest.danger;
        case .info: Forest.accentSoftText
        }
    }
    private var bg: Color {
        switch tone {
        case .caution: Forest.cautionSoft;
        case .danger: Forest.dangerSoft;
        case .info: Forest.accentSoft
        }
    }
}

struct ModeDot: View {
    let mode: JargonMode
    var body: some View {
        Circle().fill(mode.tint).frame(width: 10, height: 10)
            .overlay(Circle().strokeBorder(Forest.separator, lineWidth: mode == .plain ? 1 : 0))
            .accessibilityHidden(true)
    }
}
