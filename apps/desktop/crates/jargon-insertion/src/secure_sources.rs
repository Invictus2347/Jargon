//! Sources Jargon never reads context from, whatever the user asks.
//! Screen context is allowed for ordinary apps by default; this list plus the
//! native secure-field checks is the standing refusal.

/// Password managers, credential prompts and the lock/login screen.
pub const DENIED_BUNDLES: &[&str] = &[
    "com.1password.1password",
    "com.1password.1password7",
    "com.agilebits.onepassword7",
    "com.agilebits.onepassword-osx",
    "com.bitwarden.desktop",
    "com.apple.keychainaccess",
    "com.apple.Passwords",
    "com.apple.Passwords-Settings.extension",
    "com.lastpass.LastPass",
    "com.lastpass.lastpassmacdesktop",
    "com.dashlane.dashlanephonefinal",
    "com.dashlane.Dashlane",
    "org.keepassxc.keepassxc",
    "com.keepersecurity.passwordmanager",
    "in.sinew.Enpass-Desktop",
    "me.proton.pass.electron",
    "me.proton.pass.catalyst",
    "com.nordpass.macos.beta",
    "com.nordpass.macos",
    "com.apple.loginwindow",
    "com.apple.ScreenSaver.Engine",
    "com.apple.SecurityAgent",
    "com.apple.LocalAuthentication.UIAgent",
    "com.apple.AuthenticationServicesCore.AuthenticationServicesAgent",
];

/// Case-insensitive: bundle identifiers are compared without regard to case by macOS.
pub fn denied(bundle: &str) -> bool {
    DENIED_BUNDLES
        .iter()
        .any(|id| id.eq_ignore_ascii_case(bundle))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_managers_and_lock_screen_are_denied_ordinary_apps_are_not() {
        for id in [
            "com.1password.1password",
            "com.bitwarden.desktop",
            "com.apple.keychainaccess",
            "com.apple.Passwords",
            "com.apple.loginwindow",
            "COM.APPLE.PASSWORDS",
        ] {
            assert!(denied(id), "{id}");
        }
        for id in [
            "com.apple.TextEdit",
            "com.apple.Safari",
            "com.tinyspeck.slackmacgap",
            "",
        ] {
            assert!(!denied(id), "{id}");
        }
    }
}
