//! Platform-aware shortcut text for native strings. Mirrors `src/shortcut.ts`:
//! the stored accelerator ("Alt+Space") never changes; only display does.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Other,
}

pub const fn current() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Mac
    } else {
        Platform::Other
    }
}

/// "⌥ Space" on macOS, "Alt+Space" elsewhere.
pub fn display(accelerator: &str) -> String {
    display_for(accelerator, current())
}

pub fn display_for(accelerator: &str, platform: Platform) -> String {
    use crate::keys::{self, ANY, BOTH, LEFT, RIGHT};
    let mac = platform == Platform::Mac;
    // CommandOrControl resolves for the platform being displayed.
    let resolved = accelerator
        .split('+')
        .map(|token| match token.trim().to_ascii_lowercase().as_str() {
            "commandorcontrol" | "commandorctrl" | "cmdorcontrol" | "cmdorctrl" => {
                if mac {
                    "Super"
                } else {
                    "Control"
                }
            }
            _ => token,
        })
        .collect::<Vec<_>>()
        .join("+");
    let Some(combo) = keys::parse(&resolved) else {
        return accelerator.into();
    };
    let super_word = if cfg!(target_os = "windows") {
        "Win"
    } else {
        "Super"
    };
    let mut parts: Vec<String> = vec![];
    for (family, glyph, word) in [
        (keys::FN, "fn", "Fn"),
        (keys::CONTROL, "⌃", "Ctrl"),
        (keys::ALT, "⌥", "Alt"),
        (keys::SHIFT, "⇧", "Shift"),
        (keys::SUPER, "⌘", super_word),
        (keys::CAPS, "⇪", "Caps Lock"),
    ] {
        let name = if mac { glyph } else { word };
        match combo.mods[family] {
            ANY => parts.push(name.into()),
            LEFT => parts.push(format!("Left {name}")),
            RIGHT => parts.push(format!("Right {name}")),
            BOTH => {
                parts.push(format!("Left {name}"));
                parts.push(format!("Right {name}"));
            }
            _ => {}
        }
    }
    for code in &combo.keys {
        if let Some(def) = keys::key_by_code(*code) {
            parts.push(keys::key_label(def, mac));
        }
    }
    parts.join(if mac { " " } else { "+" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_gets_glyph_keycaps_and_others_get_words() {
        assert_eq!(display_for("Alt+Space", Platform::Mac), "⌥ Space");
        assert_eq!(display_for("Alt+Space", Platform::Other), "Alt+Space");
        assert_eq!(display_for("Alt+Shift+Space", Platform::Mac), "⌥ ⇧ Space");
    }

    #[test]
    fn modifiers_use_system_order_and_aliases_resolve() {
        assert_eq!(
            display_for("Shift+Super+Alt+Control+a", Platform::Mac),
            "⌃ ⌥ ⇧ ⌘ A"
        );
        assert_eq!(display_for("Option+Space", Platform::Mac), "⌥ Space");
        assert_eq!(display_for("CmdOrCtrl+K", Platform::Mac), "⌘ K");
        assert_eq!(display_for("CmdOrCtrl+K", Platform::Other), "Ctrl+K");
        assert_eq!(display_for("Alt+ArrowUp", Platform::Mac), "⌥ ↑");
    }

    #[test]
    fn modifier_only_chords_show_just_the_modifiers() {
        assert_eq!(display_for("Alt+Super", Platform::Mac), "⌥ ⌘");
        assert_eq!(display_for("Super+Control", Platform::Mac), "⌃ ⌘");
        assert_eq!(display_for("Control+Alt", Platform::Other), "Ctrl+Alt");
        // A lone modifier is not a shortcut, so it is shown as stored.
        assert_eq!(display_for("Alt", Platform::Mac), "Alt");
    }

    #[test]
    fn unparseable_text_is_shown_as_stored() {
        assert_eq!(display_for("Banana+Space", Platform::Mac), "Banana+Space");
        assert_eq!(display_for("Alt++", Platform::Mac), "Alt++");
        assert_eq!(display_for("", Platform::Mac), "");
    }

    #[test]
    fn every_new_key_kind_has_a_keycap() {
        assert_eq!(display_for("Fn+J", Platform::Mac), "fn J");
        assert_eq!(
            display_for("RightAlt+RightSuper", Platform::Mac),
            "Right ⌥ Right ⌘"
        );
        assert_eq!(
            display_for("LeftSuper+RightSuper", Platform::Mac),
            "Left ⌘ Right ⌘"
        );
        assert_eq!(display_for("CapsLock+Shift", Platform::Mac), "⇧ ⇪");
        assert_eq!(display_for("J+K", Platform::Mac), "J K");
        assert_eq!(display_for("Semicolon+Quote", Platform::Mac), "; '");
        assert_eq!(display_for("Alt+Delete", Platform::Mac), "⌥ ⌦");
        assert_eq!(display_for("Alt+Backspace", Platform::Mac), "⌥ ⌫");
        assert_eq!(display_for("Shift+F13", Platform::Mac), "⇧ F13");
        assert_eq!(
            display_for("RightAlt+Space", Platform::Other),
            "Right Alt+Space"
        );
    }
}
