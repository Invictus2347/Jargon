import Foundation
import JargonCore

/// Read-only view of the user's settings in the App Group.
/// `AppGroupSettingsStore.key` in the App Group suite, decoded with the app's tolerant decoder.
/// Without Full Access, defaults apply (cursor context OFF, haptics on). The keyboard never writes settings.
enum KeyboardSettings {
    static let defaultsKey = AppGroupSettingsStore.key

    static func load(hasFullAccess: Bool) -> JargonSettings {
        guard hasFullAccess,
            let defaults = UserDefaults(suiteName: FlowIPC.appGroup),
            let data = defaults.data(forKey: defaultsKey)
        else { return JargonSettings() }
        return AppGroupSettingsStore.decode(data)
    }
}

/// The keyboard's own preference (its private container, no Full Access needed).
enum KeyboardLocalPrefs {
    private static let modeKey = "jargon.keyboard.mode"
    static func lastMode() -> JargonMode? {
        UserDefaults.standard.string(forKey: modeKey).flatMap(JargonMode.init(rawValue:))
    }
    static func setLastMode(_ mode: JargonMode) {
        UserDefaults.standard.set(mode.rawValue, forKey: modeKey)
    }
}
