import SwiftUI
import UIKit
import JargonCore

/// The QWERTY: letters, numbers and symbols pages, shift/caps, delete with repeat, space with cursor drag,
/// globe (only when the system asks for one), and a return key that follows the field's return-key type.
struct KeyGrid: View {
    @Environment(TypingModel.self) private var typing

    private static let letters = ["qwertyuiop", "asdfghjkl", "zxcvbnm"]
    private static let numbers = ["1234567890", "-/:;()$&@\"", ".,?!'"]
    private static let symbols = ["[]{}#%^*+=", "_\\|~<>€£¥•", ".,?!'"]

    var body: some View {
        GeometryReader { geo in
            let u = geo.size.width / 10
            let rowH = (geo.size.height - 4) / 4
            VStack(spacing: 0) {
                firstRow(u: u, h: rowH)
                secondRow(u: u, h: rowH)
                thirdRow(u: u, h: rowH)
                bottomRow(u: u, h: rowH, total: geo.size.width)
            }
            .padding(.top, 2)
            .padding(.bottom, 2)
        }
    }

    private var rows: [String] {
        switch typing.page {
        case .letters: Self.letters
        case .numbers: Self.numbers
        case .symbols: Self.symbols
        }
    }

    private var shiftValue: String {
        switch typing.shift {
        case .off: "Off"
        case .once: "On for the next letter"
        case .locked: "Caps lock on"
        }
    }

    private func rowZ(_ row: Int) -> Double { typing.pressedRow == row ? 10 : 0 }

    // MARK: Rows

    private func firstRow(u: CGFloat, h: CGFloat) -> some View {
        HStack(spacing: 0) {
            ForEach(Array(rows[0].enumerated()), id: \.offset) { index, ch in
                charKey(String(ch), width: u, height: h, row: 0, edge: index == 0 ? .leading : index == 9 ? .trailing : .center)
            }
        }
        .zIndex(rowZ(0))
    }

    private func secondRow(u: CGFloat, h: CGFloat) -> some View {
        let chars = Array(rows[1])
        let inset = typing.page == .letters ? u / 2 : 0
        let keyW = typing.page == .letters ? u : u
        return HStack(spacing: 0) {
            Spacer(minLength: 0).frame(width: inset)
            ForEach(Array(chars.enumerated()), id: \.offset) { _, ch in
                charKey(String(ch), width: keyW, height: h, row: 1, edge: .center)
            }
            Spacer(minLength: 0).frame(width: inset)
        }
        .zIndex(rowZ(1))
    }

    private func thirdRow(u: CGFloat, h: CGFloat) -> some View {
        HStack(spacing: 0) {
            if typing.page == .letters {
                KeyCap(
                    role: .special, width: u * 1.5, height: h, row: 2, highlighted: typing.shift != .off,
                    accessibilityName: "Shift", accessibilityValue: shiftValue,
                    action: { typing.shiftTapped() }
                ) {
                    Image(systemName: typing.shift == .locked ? "capslock.fill" : typing.shift == .once ? "shift.fill" : "shift")
                        .font(.system(size: 17, weight: .regular))
                }
                ForEach(Array(rows[2].enumerated()), id: \.offset) { _, ch in
                    charKey(String(ch), width: u, height: h, row: 2, edge: .center)
                }
            } else {
                KeyCap(
                    role: .special, width: u * 1.5, height: h, row: 2,
                    accessibilityName: typing.page == .numbers ? "More symbols" : "Numbers",
                    action: { typing.setPage(typing.page == .numbers ? .symbols : .numbers) }
                ) {
                    Text(typing.page == .numbers ? "#+=" : "123").font(.system(size: 15))
                }
                ForEach(Array(rows[2].enumerated()), id: \.offset) { _, ch in
                    charKey(String(ch), width: u * 1.4, height: h, row: 2, edge: .center)
                }
            }
            Spacer(minLength: 0)
            deleteKey(width: u * 1.5, height: h)
        }
        .zIndex(rowZ(2))
    }

    private func bottomRow(u: CGFloat, h: CGFloat, total: CGFloat) -> some View {
        let toggleW = u * 1.35
        // The controller is reached through the typing model's weak host: a strong reference held by this
        // view would cycle with the hosting controller the view controller owns.
        let globeController = typing.needsGlobe ? typing.host?.inputController : nil
        let globeW = globeController != nil ? u * 1.0 : 0
        let returnW = u * 2.1
        let extras: [String] = typing.isEmailField ? ["@", "."] : typing.isURLField ? [".", "/"] : []
        let extraW = u * 0.85 * CGFloat(extras.count)
        let spaceW = max(u * 3, total - toggleW - globeW - returnW - extraW)
        return HStack(spacing: 0) {
            KeyCap(
                role: .special, width: toggleW, height: h, row: 3,
                accessibilityName: typing.page == .letters ? "Numbers" : "Letters",
                action: { typing.setPage(typing.page == .letters ? .numbers : .letters) }
            ) {
                Text(typing.page == .letters ? "123" : "ABC").font(.system(size: 15))
            }
            if let controller = globeController {
                KeyCap(
                    role: .special, width: globeW, height: h, row: 3, nativeTouch: true,
                    accessibilityName: "Next keyboard", action: {}
                ) {
                    GlobeButton(controller: controller)
                }
            }
            ForEach(extras, id: \.self) { ch in
                charKey(ch, width: u * 0.85, height: h, row: 3, edge: .center)
            }
            SpaceKey(width: spaceW, height: h)
            KeyCap(
                role: typing.returnIsAccent ? .accent : .special, width: returnW, height: h, row: 3,
                accessibilityName: typing.returnTitle, action: { typing.returnKey() }
            ) {
                Text(typing.returnTitle).font(.system(size: 16))
            }
        }
        .zIndex(rowZ(3))
    }

    private func charKey(_ ch: String, width: CGFloat, height: CGFloat, row: Int, edge: PopupEdge) -> some View {
        let shown = typing.page == .letters && typing.shift != .off ? ch.uppercased() : ch
        return KeyCap(
            role: .letter, width: width, height: height, row: row, callout: shown, edge: edge,
            accessibilityName: shown, action: { typing.type(ch) }
        ) {
            Text(shown).font(.system(size: 25, weight: .regular))
        }
    }

    private func deleteKey(width: CGFloat, height: CGFloat) -> some View {
        KeyCap(
            role: .special, width: width, height: height, row: 2, fireOnDown: true, repeats: true,
            accessibilityName: "Delete", action: { typing.deleteBackward() }
        ) {
            Image(systemName: "delete.left").font(.system(size: 18, weight: .regular))
        }
    }
}

/// Space bar: tap types a space; dragging sideways moves the cursor instead.
private struct SpaceKey: View {
    let width: CGFloat
    let height: CGFloat
    @Environment(TypingModel.self) private var typing
    @Environment(\.colorScheme) private var scheme
    @State private var down = false
    @State private var lastX: CGFloat?
    @State private var moved = false

    var body: some View {
        let palette = KeyPalette(dark: scheme == .dark)
        ZStack {
            RoundedRectangle(cornerRadius: 8, style: .continuous)
                .fill(down ? palette.pressed : palette.letter)
                .shadow(color: palette.keyShadow, radius: 0, y: 1)
                .padding(.horizontal, 3).padding(.vertical, 5.5)
            Text("space").font(.system(size: 15)).foregroundStyle(palette.label)
        }
        .frame(width: width, height: height)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { value in
                    if !down {
                        down = true; moved = false; lastX = value.location.x
                        typing.pressed(row: 3); typing.host?.feedback(.key); typing.spaceDragBegan()
                        return
                    }
                    guard abs(value.translation.width) > 10 || moved else { return }
                    let dx = value.location.x - (lastX ?? value.location.x)
                    lastX = value.location.x
                    if typing.spaceDragChanged(deltaX: dx) { moved = true }
                }
                .onEnded { _ in
                    typing.released(row: 3)
                    if down, !moved { typing.space() }
                    down = false; lastX = nil; moved = false
                }
        )
        .accessibilityElement()
        .accessibilityLabel("Space")
        .accessibilityAddTraits(.isKeyboardKey)
        .accessibilityAction { typing.space() }
    }
}

/// UIKit globe so `handleInputModeList(from:with:)` receives the touch events it needs for the keyboard list.
private struct GlobeButton: UIViewRepresentable {
    let controller: UIInputViewController

    func makeUIView(context: Context) -> UIButton {
        let button = UIButton(type: .system)
        button.setImage(UIImage(systemName: "globe", withConfiguration: UIImage.SymbolConfiguration(pointSize: 17)), for: .normal)
        button.tintColor = .label
        button.addTarget(controller, action: #selector(UIInputViewController.handleInputModeList(from:with:)), for: .allTouchEvents)
        button.accessibilityLabel = "Next keyboard"
        return button
    }

    func updateUIView(_ uiView: UIButton, context: Context) {}
}
