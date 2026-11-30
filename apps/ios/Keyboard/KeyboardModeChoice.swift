import Foundation
import JargonCore

/// Which mode the keyboard starts in. The keyboard remembers the mode the user last picked, but a change of
/// the default mode in the app must still reach a keyboard that has already been used.
///
/// `basedOnDefault` records the app default that the remembered mode was last reconciled with. When the
/// app's default differs from it, the user changed the default since, so the new default wins (and the
/// keyboard remembers it). While the default is unchanged, the user's own pick stays.
enum KeyboardModeChoice {
    struct Result: Equatable {
        var mode: JargonMode
        var basedOnDefault: JargonMode
    }

    static func resolve(lastMode: JargonMode?, basedOnDefault: JargonMode?, appDefault: JargonMode) -> Result {
        guard let lastMode else { return Result(mode: appDefault, basedOnDefault: appDefault) }
        // A keyboard from before this was tracked has a remembered mode and no basis: keep the pick.
        guard let basedOnDefault else { return Result(mode: lastMode, basedOnDefault: appDefault) }
        if basedOnDefault != appDefault { return Result(mode: appDefault, basedOnDefault: appDefault) }
        return Result(mode: lastMode, basedOnDefault: appDefault)
    }

    private static let basisKey = "jargon.keyboard.modeBasedOnDefault"

    static func storedBasis() -> JargonMode? {
        UserDefaults.standard.string(forKey: basisKey).flatMap(JargonMode.init(rawValue:))
    }

    static func storeBasis(_ mode: JargonMode) {
        UserDefaults.standard.set(mode.rawValue, forKey: basisKey)
    }
}
