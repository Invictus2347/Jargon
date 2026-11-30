import SwiftUI
import JargonCore

/// The speech-line pill: the only place gradients/glow would ever live, and it uses none.
/// Bars show the real input level the session reports. When no level is being reported the lines rest flat.
/// Mode color while listening; green once a result exists; red only when the meter reports clipping.
struct SpeechLines: View {
    let mode: JargonMode
    let phase: FlowPhase
    /// Oldest to newest, 0...1, fed by `FlowState.level` while recording.
    let levels: [Float]

    private var isLive: Bool { phase == .recording }
    private var tint: Color { phase == .ready ? JargonTheme.inserted : JargonTheme.line(for: mode) }
    private var restingOpacity: Double {
        switch phase {
        case .recording: 1
        case .transcribing, .composing, .ready: 0.75
        default: 0.3
        }
    }

    var body: some View {
        Canvas { context, size in
            let barWidth: CGFloat = 3, gap: CGFloat = 3.5
            let count = max(1, Int((size.width + gap) / (barWidth + gap)))
            let recent = Array(levels.suffix(count))
            let padded = Array(repeating: Float(0), count: max(0, count - recent.count)) + recent
            let total = CGFloat(count) * (barWidth + gap) - gap
            let originX = (size.width - total) / 2
            for (index, value) in padded.enumerated() {
                let level = CGFloat(min(1, max(0, value)).squareRoot())
                let height = max(3, level * size.height)
                let rect = CGRect(
                    x: originX + CGFloat(index) * (barWidth + gap), y: (size.height - height) / 2,
                    width: barWidth, height: height)
                let color = (isLive && value >= 0.95) ? JargonTheme.clipping : tint
                context.fill(Path(roundedRect: rect, cornerRadius: barWidth / 2), with: .color(color.opacity(isLive ? 1 : restingOpacity)))
            }
        }
        .frame(height: 30)
        .padding(.horizontal, Space.s5)
        .padding(.vertical, Space.s4)
        .frame(maxWidth: .infinity)
        .background { Capsule().fill(Color(.sRGB, red: 0.1, green: 0.1, blue: 0.11)).overlay(Capsule().fill(JargonTheme.pillSurface)) }
        .overlay(Capsule().strokeBorder(Color.white.opacity(0.14), lineWidth: 0.5))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityText)
    }

    private var accessibilityText: String {
        switch phase {
        case .recording: "Listening in \(mode.title) mode"
        case .transcribing: "Transcribing"
        case .composing: "Rewriting"
        case .ready: "Result ready"
        default: "Microphone idle"
        }
    }
}
