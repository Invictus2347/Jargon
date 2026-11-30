import SwiftUI
import JargonCore

/// Dark capsule with the speech line: mode-coloured while listening, green only after a confirmed insert.
/// It only says what the app's actual state says; an unarmed app never shows a live line.
struct SpeechLinePill: View {
    let presentation: FlowClient.Presentation
    let mode: JargonMode
    let onTap: () -> Void

    var body: some View {
        ZStack {
            Capsule().fill(JargonTheme.pillSurface)
            if case .notice(let text, let isError) = presentation {
                // Reasons and faults can be a sentence: two lines, no line graphic.
                Text(text)
                    .font(.system(size: 11.5, weight: .medium))
                    .foregroundStyle(isError ? Color(hex: 0xFFB259) : .white.opacity(0.9))
                    .multilineTextAlignment(.center)
                    .lineLimit(2)
                    .minimumScaleFactor(0.85)
                    .padding(.horizontal, 12)
            } else {
                VStack(spacing: 3) {
                    caption
                        .font(.system(size: 12, weight: .medium))
                        .lineLimit(1)
                        .truncationMode(.head)
                        .frame(maxWidth: .infinity)
                    line.frame(height: 14)
                }
                .padding(.horizontal, 12)
            }
        }
        .frame(height: 40)
        .frame(maxWidth: .infinity)
        .contentShape(Capsule())
        .onTapGesture(perform: onTap)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spoken)
    }

    private var lineColor: Color { JargonTheme.line(for: mode) }

    @ViewBuilder private var caption: some View {
        switch presentation {
        case .noFullAccess: Text("Full Access is off").foregroundStyle(Color(hex: 0xFFB259))
        case .offline: Text("Tap to start").foregroundStyle(.white.opacity(0.9))
        case .opening: Text("Opening Jargon…").foregroundStyle(.white.opacity(0.85))
        case .ready: Text("Ready").foregroundStyle(.white.opacity(0.9))
        case .starting: Text("Starting…").foregroundStyle(.white.opacity(0.85))
        case .recording(_, let partial):
            if let partial, !partial.isEmpty { Text(partial).foregroundStyle(.white) } else { Text("Listening…").foregroundStyle(.white.opacity(0.9)) }
        case .transcribing: Text("Transcribing…").foregroundStyle(.white.opacity(0.85))
        case .composing: Text(mode == .plain ? "Finishing…" : "Writing…").foregroundStyle(.white.opacity(0.85))
        case .autoPrompting(let provider):
            Text("Auto Prompt · \(provider.title)…").foregroundStyle(.white.opacity(0.85))
        case .busyElsewhere: Text("Busy in Jargon").foregroundStyle(.white.opacity(0.7))
        case .inserted: Text("Inserted").foregroundStyle(JargonTheme.inserted)
        case .notice(let text, let isError): Text(text).foregroundStyle(isError ? Color(hex: 0xFFB259) : .white.opacity(0.9))
        }
    }

    @ViewBuilder private var line: some View {
        switch presentation {
        case .recording(let level, _):
            WaveLine(level: level, color: lineColor)
        case .inserted:
            Capsule().fill(JargonTheme.inserted).frame(height: 2.5).padding(.horizontal, 4)
        case .autoPrompting:
            Capsule().fill(JargonTheme.line(for: .prompt).opacity(0.55)).frame(height: 2).padding(.horizontal, 4)
        case .transcribing, .composing, .starting, .opening:
            Capsule().fill(lineColor.opacity(0.55)).frame(height: 2).padding(.horizontal, 4)
        case .ready:
            Capsule().fill(lineColor.opacity(0.45)).frame(height: 1.5).padding(.horizontal, 4)
        default:
            Capsule().fill(.white.opacity(0.15)).frame(height: 1.5).padding(.horizontal, 4)
        }
    }

    private var spoken: String {
        switch presentation {
        case .noFullAccess: "Full Access is off"
        case .offline: "Not listening. Tap the microphone to start."
        case .opening: "Opening Jargon"
        case .ready: "Ready to dictate"
        case .starting: "Starting"
        case .recording(_, let partial): "Listening. \(partial ?? "")"
        case .transcribing: "Transcribing"
        case .composing: "Writing"
        case .autoPrompting(let provider): "Auto Prompt is rewriting your selection with \(provider.title)"
        case .busyElsewhere: "Jargon is busy"
        case .inserted: "Inserted"
        case .notice(let text, _): text
        }
    }
}

/// Live input line. Amplitude follows the app's real meter; with silence it is a flat line.
private struct WaveLine: View {
    let level: Float
    let color: Color
    @State private var smoother = LevelSmoother()

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30.0)) { timeline in
            Canvas { context, size in
                let t = timeline.date.timeIntervalSinceReferenceDate
                let amp = CGFloat(smoother.step(toward: min(1, max(0, level) * 1.6))) * (size.height / 2 - 1)
                var path = Path()
                let mid = size.height / 2
                var x: CGFloat = 4
                path.move(to: CGPoint(x: x, y: mid))
                while x <= size.width - 4 {
                    let envelope = sin((x - 4) / max(1, size.width - 8) * .pi)
                    let y = mid + sin(x / 9 + CGFloat(t) * 9) * amp * envelope
                    path.addLine(to: CGPoint(x: x, y: y))
                    x += 2
                }
                context.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round))
            }
        }
    }
}

private final class LevelSmoother {
    private var value: Float = 0
    func step(toward target: Float) -> Float {
        value += (target - value) * (target > value ? 0.5 : 0.15)
        return value
    }
}
