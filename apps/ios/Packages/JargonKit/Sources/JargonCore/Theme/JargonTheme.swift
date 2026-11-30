import SwiftUI

/// Forest tokens for iOS; they mirror the desktop tokens in apps/desktop/src/tokens.css.
public enum JargonTheme {
    public static let forest = Color(hex: 0x1C3D33)
    public static let chalk = Color(hex: 0xF2F5EF)
    public static let sage = Color(hex: 0x97AAA0)
    public static let selection = Color(hex: 0xD5E2D7)
    public static let accentSoft = Color(hex: 0xE2EDE8)
    public static let caution = Color(hex: 0x94571F)

    /// Speech-line colors: mode while listening, green only after a confirmed insert.
    public static func line(for mode: JargonMode) -> Color {
        switch mode {
        case .plain: Color(hex: 0xFFFFFF)
        case .prompt: Color(hex: 0x0A84FF)
        case .command: Color(hex: 0xFF9F0A)
        }
    }
    public static let inserted = Color(hex: 0x30D158)
    public static let clipping = Color(hex: 0xFF453A)
    /// Dark capsule used for the recording pill in both themes (desktop --pill-surface).
    public static let pillSurface = Color(.sRGB, red: 30 / 255, green: 30 / 255, blue: 32 / 255, opacity: 0.78)

    public enum Space {
        public static let s1: CGFloat = 4, s2: CGFloat = 8, s3: CGFloat = 12, s4: CGFloat = 16, s5: CGFloat = 20, s6: CGFloat = 24, s7: CGFloat = 32
    }
    public enum Radius { public static let sm: CGFloat = 6, md: CGFloat = 10, lg: CGFloat = 14, xl: CGFloat = 22 }
}

public extension Color {
    init(hex: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255, opacity: opacity)
    }
}
