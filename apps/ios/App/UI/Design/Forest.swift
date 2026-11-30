import SwiftUI
import UIKit
import JargonCore

/// Adaptive Forest tokens for the app UI. Light values start from `JargonTheme` (chalk, forest, accent-soft,
/// selection, caution); dark values and the in-between neutrals come from desktop `tokens.css`.
enum Forest {
    private static func adaptive(_ light: UInt32, _ dark: UInt32) -> Color {
        Color(
            uiColor: UIColor { trait in
                UIColor(hex: trait.userInterfaceStyle == .dark ? dark : light)
            })
    }

    // Surfaces
    static let bg = adaptive(0xF2F5EF, 0x141A17)  // chalk / --bg dark
    static let surface = adaptive(0xFFFFFF, 0x1E2824)
    static let sunken = adaptive(0xEAF0EC, 0x18201D)
    static let selected = adaptive(0xD5E2D7, 0x2B3933)  // JargonTheme.selection
    static let separator = adaptive(0xE1E8E4, 0x29342F)

    // Text
    static let text = adaptive(0x1C3D33, 0xE9F1ED)  // JargonTheme.forest
    static let textBody = adaptive(0x2B493E, 0xD2DDD7)
    static let textSecondary = adaptive(0x5C7468, 0x97ABA1)
    static let textTertiary = adaptive(0x8A9B93, 0x6C7F76)

    // Accent
    static let accent = adaptive(0x1C3D33, 0xA6D1BA)
    static let onAccent = adaptive(0xF0F6F3, 0x0F231A)
    static let accentSoft = adaptive(0xE2EDE8, 0x233630)  // JargonTheme.accentSoft
    static let accentSoftText = adaptive(0x2D5A49, 0xB4DAC5)
    static let switchOn = adaptive(0x2C7A55, 0x4FA77A)

    // Status
    static let positive = adaptive(0x2E7A52, 0x8DCFA5)
    static let positiveSoft = adaptive(0xE0F0E6, 0x1D3328)
    static let caution = adaptive(0x94571F, 0xE6AE78)  // JargonTheme.caution
    static let cautionSoft = adaptive(0xF7ECDC, 0x372A1D)
    static let danger = adaptive(0xA6402D, 0xEF9F8B)
    static let dangerSoft = adaptive(0xFBEBE6, 0x3A231E)

    static let shadow = Color.black.opacity(0.05)
}

extension UIColor {
    convenience init(hex: UInt32) {
        self.init(
            red: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
    }
}

typealias Space = JargonTheme.Space
typealias Radius = JargonTheme.Radius

extension JargonMode {
    var blurb: String {
        switch self {
        case .plain: "Your words, with your mappings applied. Never leaves this iPhone."
        case .prompt: "Turns what you say into a clear prompt, in the role you choose."
        case .command: "Say what to do with the text around your cursor, if you allow it in Privacy. The result lands at the cursor."
        }
    }
    var tint: Color {
        // The dictation line is white; on light surfaces use the forest ink so the dot stays visible.
        self == .plain ? Forest.textSecondary : JargonTheme.line(for: self)
    }
}

extension DictationSession {
    /// Two-way binding onto a settings field; writes go through `updateSettings` so Rust-style authority stays in the session.
    func binding<T: Sendable>(_ keyPath: WritableKeyPath<JargonSettings, T>) -> Binding<T> {
        Binding(
            get: { self.settings[keyPath: keyPath] },
            set: { value in self.updateSettings { $0[keyPath: keyPath] = value } })
    }
}
