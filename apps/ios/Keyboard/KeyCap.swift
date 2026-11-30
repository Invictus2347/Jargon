import SwiftUI
import JargonCore

/// System-keyboard colours, resolved per appearance.
struct KeyPalette {
    let dark: Bool
    var letter: Color { dark ? Color(hex: 0x3B3B3D) : .white }
    var special: Color { dark ? Color(hex: 0x3B3B3D) : .white }
    /// Fill while a key is held: a visible step darker than white in light, lighter in dark.
    var pressed: Color { dark ? Color(hex: 0x5C5C5F) : Color(hex: 0xC9CDD4) }
    var accent: Color { dark ? Color(hex: 0x0A84FF) : Color(hex: 0x007AFF) }
    var label: Color { dark ? .white : .black }
    var keyShadow: Color { Color.black.opacity(dark ? 0.45 : 0.28) }
}

enum KeyRole { case letter, special, accent }
enum PopupEdge { case leading, center, trailing }

/// One key. Letters act on touch-up with a magnified callout on touch-down, like the system keyboard.
/// The tappable cell includes the gutter so there are no dead zones between keys.
struct KeyCap<Content: View>: View {
    let role: KeyRole
    let width: CGFloat
    let height: CGFloat
    let row: Int
    var callout: String?
    var edge: PopupEdge = .center
    /// Act on touch-down (delete) and optionally repeat while held.
    var fireOnDown = false
    var repeats = false
    var highlighted = false
    /// The content handles its own touches (the globe's UIButton needs UIKit's input-mode list events).
    var nativeTouch = false
    var accessibilityName: String
    var accessibilityValue: String?
    let action: () -> Void
    @ViewBuilder let content: () -> Content

    @Environment(\.colorScheme) private var scheme
    @Environment(TypingModel.self) private var typing
    @State private var down = false
    @State private var repeatTask: Task<Void, Never>?
    /// True while a finger is on the key. SwiftUI resets it when the system cancels the touch (a notification
    /// pull-down, the app switcher), which `onEnded` never reports.
    @GestureState private var touching = false

    private let gutterX: CGFloat = 3
    private let gutterY: CGFloat = 5.5

    var body: some View {
        let palette = KeyPalette(dark: scheme == .dark)
        let keyW = width - gutterX * 2
        let keyH = height - gutterY * 2
        ZStack {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(fill(palette))
                .shadow(color: palette.keyShadow, radius: 0, x: 0, y: 1)
                .frame(width: keyW, height: keyH)
            content()
                .foregroundStyle(role == .accent && !down ? .white : palette.label)
                .frame(width: keyW, height: keyH)
        }
        .frame(width: width, height: height)
        .contentShape(Rectangle())
        .overlay {
            if down, let callout {
                // Bubble sits on top of the key: its bottom edge a few points above the key's top edge.
                Callout(text: callout, keyWidth: keyW, keyHeight: keyH, palette: palette, edge: edge)
                    .offset(y: -(keyH * 1.5 / 2 + keyH / 2) + 4)
                    .allowsHitTesting(false)
            }
        }
        .gesture(
            DragGesture(minimumDistance: 0)
                .updating($touching) { _, state, _ in state = true }
                .onChanged { _ in touchDown() }
                .onEnded { value in touchUp(value) },
            isEnabled: !nativeTouch
        )
        .onChange(of: touching) { _, isTouching in
            // The touch ended without `onEnded` (cancelled): release the key and stop any delete repeat.
            if !isTouching, down { touchCancelled() }
        }
        .onDisappear { touchCancelled() }
        .accessibilityElement()
        .accessibilityLabel(accessibilityName)
        .accessibilityValue(accessibilityValue ?? "")
        .accessibilityAddTraits(.isKeyboardKey)
        .accessibilityAction { action() }
    }

    private func fill(_ p: KeyPalette) -> Color {
        let base: Color =
            switch role {
            case .letter: p.letter
            case .special: highlighted ? p.letter : p.special
            case .accent: p.accent
            }
        guard down else { return base }
        switch role {
        case .letter: return p.pressed
        case .special: return p.pressed
        case .accent: return p.dark ? Color(hex: 0x5C5C5F) : .white
        }
    }

    private func touchDown() {
        guard !down else { return }
        down = true
        typing.pressed(row: row)
        typing.host?.feedback(.key)
        if fireOnDown {
            action()
            if repeats { startRepeat() }
        }
    }

    private func touchUp(_ value: DragGesture.Value) {
        let wasDown = down
        down = false
        typing.released(row: row)
        stopRepeat()
        if wasDown, !fireOnDown, abs(value.translation.width) < 70, abs(value.translation.height) < 80 {
            action()
        }
    }

    /// A cancelled touch performs no action; it only lets go of the key.
    private func touchCancelled() {
        if down { typing.released(row: row) }
        down = false
        stopRepeat()
    }

    private func startRepeat() {
        stopRepeat()
        repeatTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(420))
            var count = 0
            while !Task.isCancelled, down {
                action()
                count += 1
                try? await Task.sleep(for: .milliseconds(count > 12 ? 40 : 85))
            }
        }
    }

    private func stopRepeat() { repeatTask?.cancel(); repeatTask = nil }
}

private struct Callout: View {
    let text: String
    let keyWidth: CGFloat
    let keyHeight: CGFloat
    let palette: KeyPalette
    let edge: PopupEdge

    var body: some View {
        let w = keyWidth * 1.55
        Text(text)
            .font(.system(size: 34, weight: .regular))
            .foregroundStyle(palette.label)
            .frame(width: w, height: keyHeight * 1.5)
            .background(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .fill(palette.dark ? Color(hex: 0x58585A) : .white)
                    .shadow(color: .black.opacity(palette.dark ? 0.5 : 0.25), radius: 3, y: 1)
            )
            .offset(x: edge == .leading ? (w - keyWidth) / 2 : edge == .trailing ? -(w - keyWidth) / 2 : 0)
    }
}
