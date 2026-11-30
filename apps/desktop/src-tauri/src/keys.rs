//! Physical-key shortcut model shared by the shell and the labels. A stored
//! accelerator ("Control+Shift+Space", "RightAlt+RightSuper", "Fn+J", "J+K")
//! parses into a [`Combo`]: which modifier keys must be held (by family and
//! side) and which ordinary keys (macOS virtual key codes, so the physical key
//! is matched whatever the layout). Combos that Carbon can express (generic
//! modifiers plus one key it knows) stay Carbon hotkeys, exactly as before;
//! everything else is matched by the native key tap (`keytap.rs`). No OS calls.
use std::sync::RwLock;
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

/// Modifier families, in canonical stored and displayed order.
pub const FN: usize = 0;
pub const CONTROL: usize = 1;
pub const ALT: usize = 2;
pub const SHIFT: usize = 3;
pub const SUPER: usize = 4;
pub const CAPS: usize = 5;
pub const FAMILIES: usize = 6;

/// Which held pattern of a family is accepted: bit `p` for pattern `p`, where
/// 0 = nothing held, 1 = left (or the only key), 2 = right, 3 = both.
pub const NONE: u8 = 1 << 0;
pub const LEFT: u8 = 1 << 1;
pub const RIGHT: u8 = 1 << 2;
pub const BOTH: u8 = 1 << 3;
/// Either side, or both: what a generic "Alt" has always meant.
pub const ANY: u8 = LEFT | RIGHT | BOTH;

/// The physical modifier keys: (virtual key code, family, side bit 1 left / 2 right).
pub const MODIFIER_KEYS: [(u16, usize, u16); 10] = [
    (63, FN, 1),
    (59, CONTROL, 1),
    (62, CONTROL, 2),
    (58, ALT, 1),
    (61, ALT, 2),
    (56, SHIFT, 1),
    (60, SHIFT, 2),
    (55, SUPER, 1),
    (54, SUPER, 2),
    (57, CAPS, 1),
];

/// Set by the native tap on a Caps Lock flags event when the key is physically
/// down: the Caps Lock flag itself is the lock state, not the key.
pub const CAPS_DOWN_FLAG: u64 = 1 << 62;
pub const CAPS_KEY: u16 = 57;
const SECONDARY_FN: u64 = 0x0080_0000;
/// Device-dependent side bits of CGEventFlags (IOKit NX_DEVICE*KEYMASK).
fn side_flag(code: u16) -> Option<u64> {
    Some(match code {
        59 => 0x0000_0001,
        62 => 0x0000_2000,
        56 => 0x0000_0002,
        60 => 0x0000_0004,
        55 => 0x0000_0008,
        54 => 0x0000_0010,
        58 => 0x0000_0020,
        61 => 0x0000_0040,
        _ => return None,
    })
}

pub fn modifier_slot(code: u16) -> Option<(usize, u16)> {
    MODIFIER_KEYS
        .iter()
        .find(|(key, _, _)| *key == code)
        .map(|(_, family, side)| (*family, *side))
}

/// Whether the modifier key `code` is down after a flags-changed event.
pub fn modifier_down(code: u16, flags: u64) -> Option<bool> {
    match code {
        63 => Some(flags & SECONDARY_FN != 0),
        57 => Some(flags & CAPS_DOWN_FLAG != 0),
        _ => side_flag(code).map(|bit| flags & bit != 0),
    }
}

/// Held modifier keys, two bits per family.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held(pub u16);
impl Held {
    pub fn pattern(self, family: usize) -> u8 {
        ((self.0 >> (2 * family)) & 3) as u8
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn with(self, code: u16, down: bool) -> Self {
        let Some((family, side)) = modifier_slot(code) else {
            return self;
        };
        let bit = side << (2 * family);
        Held(if down { self.0 | bit } else { self.0 & !bit })
    }
    pub fn contains(self, code: u16) -> bool {
        modifier_slot(code).is_some_and(|(family, side)| self.0 & (side << (2 * family)) != 0)
    }
    /// The modifier key codes held, for a resync against the hardware state.
    pub fn codes(self) -> impl Iterator<Item = u16> {
        MODIFIER_KEYS
            .into_iter()
            .filter(move |(code, _, _)| self.contains(*code))
            .map(|(code, _, _)| code)
    }
    /// Build from (family, pattern) pairs, for tests.
    #[cfg(test)]
    pub fn of(patterns: &[(usize, u8)]) -> Self {
        Held(patterns.iter().fold(0, |acc, (family, pattern)| {
            acc | (u16::from(*pattern) << (2 * family))
        }))
    }
}

/// Every held family is accepted, and every required family is held.
pub fn mods_match(accept: &[u8; FAMILIES], held: Held) -> bool {
    (0..FAMILIES).all(|family| accept[family] >> held.pattern(family) & 1 == 1)
}
/// Something is held that this target can never accept, so stepping down from
/// it is not a press (Option+Command+Shift released to Option+Command).
pub fn mods_extra(accept: &[u8; FAMILIES], held: Held) -> bool {
    (0..FAMILIES).any(|family| {
        let pattern = held.pattern(family);
        pattern != 0 && accept[family] >> pattern & 1 == 0 && {
            // Holding one side of a two-sided requirement is progress, not extra.
            !(accept[family] == BOTH && pattern != 3)
        }
    })
}

pub struct KeyDef {
    pub code: u16,
    /// Stored token.
    pub name: &'static str,
    /// macOS keycap on a US layout; the current layout overrides printable keys.
    pub mac: &'static str,
    /// Word form for other platforms and for screen readers.
    pub word: &'static str,
    pub carbon: Option<Code>,
    /// Typed text depends on the layout, so the label is looked up natively.
    pub printable: bool,
}
macro_rules! keys {
    ($( $code:literal $name:literal $mac:literal $word:literal $carbon:expr, $printable:literal; )*) => {
        pub const KEYS: &[KeyDef] = &[$(
            KeyDef {
                code: $code,
                name: $name,
                mac: $mac,
                word: $word,
                carbon: $carbon,
                printable: $printable,
            },
        )*];
    };
}
keys! {
    0 "A" "A" "A" Some(Code::KeyA), true;
    11 "B" "B" "B" Some(Code::KeyB), true;
    8 "C" "C" "C" Some(Code::KeyC), true;
    2 "D" "D" "D" Some(Code::KeyD), true;
    14 "E" "E" "E" Some(Code::KeyE), true;
    3 "F" "F" "F" Some(Code::KeyF), true;
    5 "G" "G" "G" Some(Code::KeyG), true;
    4 "H" "H" "H" Some(Code::KeyH), true;
    34 "I" "I" "I" Some(Code::KeyI), true;
    38 "J" "J" "J" Some(Code::KeyJ), true;
    40 "K" "K" "K" Some(Code::KeyK), true;
    37 "L" "L" "L" Some(Code::KeyL), true;
    46 "M" "M" "M" Some(Code::KeyM), true;
    45 "N" "N" "N" Some(Code::KeyN), true;
    31 "O" "O" "O" Some(Code::KeyO), true;
    35 "P" "P" "P" Some(Code::KeyP), true;
    12 "Q" "Q" "Q" Some(Code::KeyQ), true;
    15 "R" "R" "R" Some(Code::KeyR), true;
    1 "S" "S" "S" Some(Code::KeyS), true;
    17 "T" "T" "T" Some(Code::KeyT), true;
    32 "U" "U" "U" Some(Code::KeyU), true;
    9 "V" "V" "V" Some(Code::KeyV), true;
    13 "W" "W" "W" Some(Code::KeyW), true;
    7 "X" "X" "X" Some(Code::KeyX), true;
    16 "Y" "Y" "Y" Some(Code::KeyY), true;
    6 "Z" "Z" "Z" Some(Code::KeyZ), true;
    29 "0" "0" "0" Some(Code::Digit0), true;
    18 "1" "1" "1" Some(Code::Digit1), true;
    19 "2" "2" "2" Some(Code::Digit2), true;
    20 "3" "3" "3" Some(Code::Digit3), true;
    21 "4" "4" "4" Some(Code::Digit4), true;
    23 "5" "5" "5" Some(Code::Digit5), true;
    22 "6" "6" "6" Some(Code::Digit6), true;
    26 "7" "7" "7" Some(Code::Digit7), true;
    28 "8" "8" "8" Some(Code::Digit8), true;
    25 "9" "9" "9" Some(Code::Digit9), true;
    50 "Backquote" "`" "Backquote" Some(Code::Backquote), true;
    27 "Minus" "-" "Minus" Some(Code::Minus), true;
    24 "Equal" "=" "Equal" Some(Code::Equal), true;
    33 "BracketLeft" "[" "Left Bracket" Some(Code::BracketLeft), true;
    30 "BracketRight" "]" "Right Bracket" Some(Code::BracketRight), true;
    42 "Backslash" "\\" "Backslash" Some(Code::Backslash), true;
    41 "Semicolon" ";" "Semicolon" Some(Code::Semicolon), true;
    39 "Quote" "'" "Quote" Some(Code::Quote), true;
    43 "Comma" "," "Comma" Some(Code::Comma), true;
    47 "Period" "." "Period" Some(Code::Period), true;
    44 "Slash" "/" "Slash" Some(Code::Slash), true;
    10 "IntlBackslash" "§" "Section" None, true;
    93 "IntlYen" "¥" "Yen" None, true;
    94 "IntlRo" "_" "Ro" None, true;
    104 "Lang1" "かな" "Kana" None, false;
    102 "Lang2" "英数" "Eisu" None, false;
    49 "Space" "Space" "Space" Some(Code::Space), false;
    48 "Tab" "⇥" "Tab" Some(Code::Tab), false;
    36 "Enter" "↩" "Return" Some(Code::Enter), false;
    53 "Escape" "⎋" "Escape" Some(Code::Escape), false;
    51 "Backspace" "⌫" "Delete" Some(Code::Backspace), false;
    117 "Delete" "⌦" "Forward Delete" Some(Code::Delete), false;
    115 "Home" "↖" "Home" Some(Code::Home), false;
    119 "End" "↘" "End" Some(Code::End), false;
    116 "PageUp" "⇞" "Page Up" Some(Code::PageUp), false;
    121 "PageDown" "⇟" "Page Down" Some(Code::PageDown), false;
    126 "Up" "↑" "Up Arrow" Some(Code::ArrowUp), false;
    125 "Down" "↓" "Down Arrow" Some(Code::ArrowDown), false;
    123 "Left" "←" "Left Arrow" Some(Code::ArrowLeft), false;
    124 "Right" "→" "Right Arrow" Some(Code::ArrowRight), false;
    114 "Insert" "Help" "Help" Some(Code::Insert), false;
    122 "F1" "F1" "F1" Some(Code::F1), false;
    120 "F2" "F2" "F2" Some(Code::F2), false;
    99 "F3" "F3" "F3" Some(Code::F3), false;
    118 "F4" "F4" "F4" Some(Code::F4), false;
    96 "F5" "F5" "F5" Some(Code::F5), false;
    97 "F6" "F6" "F6" Some(Code::F6), false;
    98 "F7" "F7" "F7" Some(Code::F7), false;
    100 "F8" "F8" "F8" Some(Code::F8), false;
    101 "F9" "F9" "F9" Some(Code::F9), false;
    109 "F10" "F10" "F10" Some(Code::F10), false;
    103 "F11" "F11" "F11" Some(Code::F11), false;
    111 "F12" "F12" "F12" Some(Code::F12), false;
    105 "F13" "F13" "F13" Some(Code::F13), false;
    107 "F14" "F14" "F14" Some(Code::F14), false;
    113 "F15" "F15" "F15" Some(Code::F15), false;
    106 "F16" "F16" "F16" Some(Code::F16), false;
    64 "F17" "F17" "F17" Some(Code::F17), false;
    79 "F18" "F18" "F18" Some(Code::F18), false;
    80 "F19" "F19" "F19" Some(Code::F19), false;
    90 "F20" "F20" "F20" Some(Code::F20), false;
    82 "Numpad0" "Num 0" "Keypad 0" Some(Code::Numpad0), false;
    83 "Numpad1" "Num 1" "Keypad 1" Some(Code::Numpad1), false;
    84 "Numpad2" "Num 2" "Keypad 2" Some(Code::Numpad2), false;
    85 "Numpad3" "Num 3" "Keypad 3" Some(Code::Numpad3), false;
    86 "Numpad4" "Num 4" "Keypad 4" Some(Code::Numpad4), false;
    87 "Numpad5" "Num 5" "Keypad 5" Some(Code::Numpad5), false;
    88 "Numpad6" "Num 6" "Keypad 6" Some(Code::Numpad6), false;
    89 "Numpad7" "Num 7" "Keypad 7" Some(Code::Numpad7), false;
    91 "Numpad8" "Num 8" "Keypad 8" Some(Code::Numpad8), false;
    92 "Numpad9" "Num 9" "Keypad 9" Some(Code::Numpad9), false;
    65 "NumpadDecimal" "Num ." "Keypad Decimal" Some(Code::NumpadDecimal), false;
    67 "NumpadMultiply" "Num *" "Keypad Multiply" Some(Code::NumpadMultiply), false;
    69 "NumpadAdd" "Num +" "Keypad Plus" Some(Code::NumpadAdd), false;
    78 "NumpadSubtract" "Num -" "Keypad Minus" Some(Code::NumpadSubtract), false;
    75 "NumpadDivide" "Num /" "Keypad Divide" Some(Code::NumpadDivide), false;
    81 "NumpadEqual" "Num =" "Keypad Equals" Some(Code::NumpadEqual), false;
    76 "NumpadEnter" "⌤" "Keypad Enter" Some(Code::NumpadEnter), false;
    71 "NumLock" "⌧" "Clear" Some(Code::NumLock), false;
}

pub fn key_by_code(code: u16) -> Option<&'static KeyDef> {
    KEYS.iter().find(|key| key.code == code)
}

/// Resolve a key token: stored names plus every alias the Carbon parser and the
/// WebView `KeyboardEvent.code` use ("KeyJ", "Digit1", "ArrowUp", ";").
pub fn key_by_name(token: &str) -> Option<&'static KeyDef> {
    let lower = token.to_ascii_lowercase();
    let one = |rest: &str, test: fn(&u8) -> bool| rest.len() == 1 && test(&rest.as_bytes()[0]);
    let mapped: String = match lower.as_str() {
        "`" => "backquote".into(),
        "-" => "minus".into(),
        "=" => "equal".into(),
        "[" => "bracketleft".into(),
        "]" => "bracketright".into(),
        "\\" => "backslash".into(),
        ";" => "semicolon".into(),
        "'" => "quote".into(),
        "," => "comma".into(),
        "." => "period".into(),
        "/" => "slash".into(),
        "arrowup" => "up".into(),
        "arrowdown" => "down".into(),
        "arrowleft" => "left".into(),
        "arrowright" => "right".into(),
        "return" => "enter".into(),
        "esc" => "escape".into(),
        "forwarddelete" => "delete".into(),
        "help" => "insert".into(),
        "numpadclear" | "clear" => "numlock".into(),
        "numpadplus" | "numplus" | "numadd" => "numpadadd".into(),
        other => match (
            other.strip_prefix("key"),
            other.strip_prefix("digit"),
            other.strip_prefix("num"),
        ) {
            (Some(rest), _, _) if one(rest, u8::is_ascii_alphabetic) => rest.into(),
            (_, Some(rest), _) if one(rest, u8::is_ascii_digit) => rest.into(),
            (_, _, Some(rest)) if !rest.starts_with("pad") && rest != "lock" => {
                format!("numpad{rest}")
            }
            _ => other.into(),
        },
    };
    KEYS.iter()
        .find(|key| key.name.eq_ignore_ascii_case(&mapped))
}

/// Modifier token: (family, side 0 generic / 1 left / 2 right).
fn modifier_token(token: &str) -> Option<(usize, u8)> {
    let lower = token.to_ascii_lowercase();
    let (side, base) = if let Some(base) = lower.strip_prefix("left") {
        (1, base.to_string())
    } else if let Some(base) = lower.strip_prefix("right") {
        (2, base.to_string())
    } else if let Some(base) = lower.strip_suffix("left") {
        (1, base.to_string())
    } else if let Some(base) = lower.strip_suffix("right") {
        (2, base.to_string())
    } else {
        (0, lower)
    };
    let family = match base.as_str() {
        "control" | "ctrl" => CONTROL,
        "alt" | "option" | "opt" => ALT,
        "shift" => SHIFT,
        "super" | "command" | "cmd" | "meta" | "win" | "os" => SUPER,
        "commandorcontrol" | "commandorctrl" | "cmdorcontrol" | "cmdorctrl" if side == 0 => {
            if cfg!(target_os = "macos") {
                SUPER
            } else {
                CONTROL
            }
        }
        "fn" | "globe" | "function" if side == 0 => FN,
        "capslock" | "caps" if side == 0 => CAPS,
        _ => return None,
    };
    Some((family, side))
}

/// A parsed shortcut. `keys` keeps the recorded order for display; matching
/// treats it as a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combo {
    pub mods: [u8; FAMILIES],
    pub keys: Vec<u16>,
}

/// Two ordinary keys at most, and two keys may not be combined with modifiers:
/// "any pair of keys". A single key, or a single modifier, is never a shortcut:
/// it would fire while typing.
pub fn parse(accelerator: &str) -> Option<Combo> {
    if accelerator.trim().is_empty() || accelerator.ends_with('+') {
        return None;
    }
    // Per family: generic, left, right were named.
    let mut named = [[false; 3]; FAMILIES];
    let mut keys: Vec<u16> = vec![];
    for token in accelerator.split('+').map(str::trim) {
        if token.is_empty() {
            return None;
        }
        if let Some((family, side)) = modifier_token(token) {
            named[family][usize::from(side)] = true;
        } else {
            let key = key_by_name(token)?;
            if !keys.contains(&key.code) {
                keys.push(key.code);
            }
        }
    }
    let mut mods = [NONE; FAMILIES];
    for (family, [generic, left, right]) in named.into_iter().enumerate() {
        mods[family] = match (generic, left, right) {
            (_, true, true) => BOTH,
            (_, true, false) => LEFT,
            (_, false, true) => RIGHT,
            (true, false, false) => ANY,
            (false, false, false) => NONE,
        };
    }
    let combo = Combo { mods, keys };
    let modifiers = combo.modifier_count();
    let valid = match combo.keys.len() {
        0 => modifiers >= 2,
        1 => modifiers >= 1,
        2 => modifiers == 0,
        _ => false,
    };
    valid.then_some(combo)
}

impl Combo {
    pub fn modifier_count(&self) -> usize {
        self.mods
            .iter()
            .map(|accept| match *accept {
                NONE => 0,
                BOTH => 2,
                _ => 1,
            })
            .sum()
    }
    #[cfg(test)]
    pub fn is_modifier_only(&self) -> bool {
        self.keys.is_empty()
    }
    /// The Carbon hotkey for this combo when Carbon can express it: generic
    /// modifiers (no fn, Caps Lock or side) and one key Carbon knows. These keep
    /// working without Accessibility, exactly as every shortcut did before.
    pub fn carbon(&self) -> Option<Shortcut> {
        let [key] = self.keys.as_slice() else {
            return None;
        };
        let code = key_by_code(*key)?.carbon?;
        if self.mods[FN] != NONE || self.mods[CAPS] != NONE {
            return None;
        }
        let mut modifiers = Modifiers::empty();
        for (family, flag) in [
            (CONTROL, Modifiers::CONTROL),
            (ALT, Modifiers::ALT),
            (SHIFT, Modifiers::SHIFT),
            (SUPER, Modifiers::SUPER),
        ] {
            match self.mods[family] {
                NONE => {}
                ANY => modifiers |= flag,
                _ => return None,
            }
        }
        (!modifiers.is_empty()).then(|| Shortcut::new(Some(modifiers), code))
    }
    /// Some held state would satisfy both: the two could fire together.
    pub fn overlaps(&self, other: &Combo) -> bool {
        let mut a = self.keys.clone();
        let mut b = other.keys.clone();
        a.sort_unstable();
        b.sort_unstable();
        a == b && (0..FAMILIES).all(|family| self.mods[family] & other.mods[family] != 0)
    }
    /// Canonical stored form. Generic modifiers keep their historic names, so
    /// a Carbon-expressible combo round-trips to the text it always had.
    pub fn accelerator(&self) -> String {
        let mut parts: Vec<String> = vec![];
        for (family, name) in [
            (FN, "Fn"),
            (CONTROL, "Control"),
            (ALT, "Alt"),
            (SHIFT, "Shift"),
            (SUPER, "Super"),
            (CAPS, "CapsLock"),
        ] {
            match self.mods[family] {
                ANY => parts.push(name.into()),
                LEFT => parts.push(format!("Left{name}")),
                RIGHT => parts.push(format!("Right{name}")),
                BOTH => {
                    parts.push(format!("Left{name}"));
                    parts.push(format!("Right{name}"));
                }
                _ => {}
            }
        }
        for key in &self.keys {
            if let Some(def) = key_by_code(*key) {
                parts.push(def.name.into());
            }
        }
        parts.join("+")
    }
}

/// Labels of printable keys on the current keyboard layout, filled on the main
/// thread by the shell (macOS reads the layout there).
static LAYOUT: RwLock<Vec<(u16, String)>> = RwLock::new(Vec::new());
pub fn set_layout_labels(labels: Vec<(u16, String)>) {
    if let Ok(mut layout) = LAYOUT.write() {
        *layout = labels;
    }
}
pub fn layout_labels() -> Vec<(u16, String)> {
    LAYOUT.read().map(|l| l.clone()).unwrap_or_default()
}
/// The keycap for a key: the current layout's character for a printable key,
/// otherwise the US glyph.
pub fn key_label(def: &KeyDef, mac: bool) -> String {
    if def.printable {
        if let Some(label) = LAYOUT.read().ok().and_then(|l| {
            l.iter()
                .find(|(code, _)| *code == def.code)
                .map(|e| e.1.clone())
        }) {
            return label;
        }
    }
    if mac { def.mac } else { def.word }.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    const OPT: usize = ALT;

    #[test]
    fn every_legacy_accelerator_keeps_its_carbon_hotkey() {
        // Anything the earlier parser registered with Carbon maps to
        // the identical hotkey id, so stored settings keep working unchanged.
        for value in [
            "Control+Shift+Space",
            "Control+Shift+P",
            "Control+Shift+C",
            "Alt+Space",
            "Option+Space",
            "Cmd+Shift+KeyK",
            "Control+Shift+KeyK",
            "CommandOrControl+K",
            "Shift+Super+Alt+Control+A",
            "Alt+ArrowUp",
            "Ctrl+Up",
            "Alt+Enter",
            "Alt+Tab",
            "Alt+F5",
            "Super+F12",
            "Alt+7",
            "Alt+Digit7",
            "Alt+Escape",
        ] {
            let combo = parse(value).unwrap_or_else(|| panic!("{value}"));
            let carbon = combo.carbon().unwrap_or_else(|| panic!("{value} carbon"));
            assert_eq!(
                carbon.id(),
                Shortcut::from_str(value).unwrap().id(),
                "{value}"
            );
        }
    }

    #[test]
    fn legacy_modifier_chords_parse_to_the_same_generic_target() {
        let combo = parse("Alt+Super").unwrap();
        assert!(combo.is_modifier_only() && combo.carbon().is_none());
        assert_eq!(combo.mods[OPT], ANY);
        assert_eq!(combo.mods[SUPER], ANY);
        assert_eq!(parse("Super+Option"), Some(combo));
        assert!(parse("Control+Alt+Shift").is_some());
        // One bare modifier, or a duplicated one, would fire while typing.
        assert_eq!(parse("Alt"), None);
        assert_eq!(parse("Alt+Alt"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("Alt++"), None);
        assert_eq!(parse("Banana+Space"), None);
    }

    #[test]
    fn modifier_plus_any_key_including_fn() {
        for (value, carbon) in [
            ("Alt+Semicolon", true),
            ("Super+Backquote", true),
            ("Control+Quote", true),
            ("Alt+Delete", true),
            ("Alt+Home", true),
            ("Alt+PageDown", true),
            ("Shift+F13", true),
            ("Alt+F20", true),
            ("Control+Numpad5", true),
            ("Alt+IntlBackslash", false),
            ("Fn+J", false),
            ("Fn+Space", false),
            ("RightSuper+J", false),
            ("CapsLock+J", false),
        ] {
            let combo = parse(value).unwrap_or_else(|| panic!("{value}"));
            assert_eq!(combo.carbon().is_some(), carbon, "{value}");
            assert_eq!(combo.keys.len(), 1);
        }
        assert_eq!(parse("Alt+;").unwrap().accelerator(), "Alt+Semicolon");
        assert_eq!(parse("Option+KeyJ").unwrap().accelerator(), "Alt+J");
    }

    #[test]
    fn any_two_modifiers_with_sides_fn_and_caps_lock() {
        let right = parse("RightAlt+RightSuper").unwrap();
        assert_eq!(right.mods[ALT], RIGHT);
        assert_eq!(right.mods[SUPER], RIGHT);
        assert_eq!(right.accelerator(), "RightAlt+RightSuper");
        // Event-code spellings from the WebView resolve too.
        assert_eq!(parse("AltRight+MetaRight"), Some(right));
        let both = parse("LeftSuper+RightSuper").unwrap();
        assert_eq!(both.mods[SUPER], BOTH);
        assert_eq!(both.modifier_count(), 2);
        assert!(parse("Fn+Control").is_some());
        assert!(parse("Globe+Shift").is_some());
        assert!(parse("CapsLock+Shift").is_some());
        assert!(parse("Fn+CapsLock").is_some());
        assert_eq!(parse("Fn"), None, "fn alone is the system's key");
        assert_eq!(parse("RightSuper"), None);
    }

    #[test]
    fn two_ordinary_keys_but_never_one_and_never_more() {
        let jk = parse("J+K").unwrap();
        assert_eq!(jk.keys, vec![38, 40]);
        assert!(jk.carbon().is_none());
        assert!(parse("Semicolon+Quote").is_some());
        assert!(parse(";+'").is_some());
        assert_eq!(parse("J"), None, "a bare key would fire while typing");
        assert_eq!(parse("J+J"), None);
        assert_eq!(parse("J+K+L"), None);
        assert_eq!(parse("Alt+J+K"), None);
    }

    #[test]
    fn overlap_means_one_press_could_fire_both() {
        let generic = parse("Alt+Space").unwrap();
        assert!(generic.overlaps(&parse("Option+Space").unwrap()));
        assert!(generic.overlaps(&parse("RightAlt+Space").unwrap()));
        assert!(!parse("LeftAlt+Space")
            .unwrap()
            .overlaps(&parse("RightAlt+Space").unwrap()));
        assert!(!generic.overlaps(&parse("Alt+Shift+Space").unwrap()));
        assert!(parse("J+K").unwrap().overlaps(&parse("K+J").unwrap()));
        assert!(!parse("J+K").unwrap().overlaps(&parse("J+L").unwrap()));
    }

    #[test]
    fn modifier_state_comes_from_side_bits_fn_and_physical_caps() {
        assert_eq!(modifier_down(54, 0x10 | 0x0010_0000), Some(true));
        assert_eq!(modifier_down(55, 0x10 | 0x0010_0000), Some(false));
        assert_eq!(modifier_down(63, SECONDARY_FN), Some(true));
        assert_eq!(modifier_down(63, 0), Some(false));
        // The Caps Lock flag is the lock, not the key.
        assert_eq!(modifier_down(57, 0x0001_0000), Some(false));
        assert_eq!(modifier_down(57, CAPS_DOWN_FLAG), Some(true));
        assert_eq!(modifier_down(38, 0), None);
        let held = Held::default().with(54, true).with(58, true);
        assert_eq!(held.pattern(SUPER), 2);
        assert_eq!(held.pattern(ALT), 1);
        assert!(mods_match(&parse("Alt+RightSuper").unwrap().mods, held));
        assert!(!mods_match(
            &parse("RightAlt+RightSuper").unwrap().mods,
            held
        ));
        assert_eq!(held.codes().collect::<Vec<_>>(), vec![58, 54]);
    }
}
