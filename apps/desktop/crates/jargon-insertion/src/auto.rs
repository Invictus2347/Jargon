//! Generic dictation delivery: paste the draft into whatever app was focused
//! when recording started, or fall back to Copy. No per-app admission list.
//! Safety that matters to users is kept: secure fields refuse, a focus change
//! to another app refuses, and multi-line text never goes into a terminal.

/// The app that was frontmost when recording started. Identity, not content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppFocus {
    pub pid: i32,
    pub birth_seconds: u64,
    pub birth_micros: u64,
    /// Terminal-like app: pasted newlines can execute commands.
    pub executable: bool,
}

/// Coarse facts observed immediately before delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FocusProbe {
    /// Jargon is trusted for Accessibility (required to post Cmd+V).
    pub trusted: bool,
    /// The same process (pid and birth time) is still frontmost.
    pub front_matches: bool,
    /// macOS Secure Event Input is on (password entry somewhere).
    pub secure_input: bool,
    /// The focused element is a secure text field.
    pub secure_field: bool,
    /// Whether the focused element takes typed text.
    pub field: FieldProbe,
}

/// Whether the focused element takes typed text. Only a positive "not editable"
/// refuses: some apps expose no focused element at all, and the paste receipt
/// still catches a paste that nothing read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldProbe {
    #[default]
    Unknown,
    Editable,
    NotEditable,
}
impl FieldProbe {
    pub(crate) fn from_native(value: i32) -> Self {
        match value {
            1 => Self::Editable,
            2 => Self::NotEditable,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoDecision {
    /// Paste into the focused field and restore the prior clipboard.
    Paste,
    /// Put the draft on the clipboard and tell the user why.
    Copy(super::Reason),
    /// Nothing to deliver to: keep the draft in Jargon's review.
    Keep,
}

/// Pure decision. Order matters: secure refusal wins over everything else.
pub fn decide(recorded: Option<&AppFocus>, probe: &FocusProbe, text: &str) -> AutoDecision {
    use super::Reason;
    let Some(recorded) = recorded else {
        return AutoDecision::Keep;
    };
    if text.trim().is_empty() {
        return AutoDecision::Keep;
    }
    if probe.secure_field || probe.secure_input {
        return AutoDecision::Copy(Reason::SecureField);
    }
    if !probe.front_matches {
        return AutoDecision::Copy(Reason::TargetChanged);
    }
    if !probe.trusted {
        return AutoDecision::Copy(Reason::PermissionRequired);
    }
    if recorded.executable && text.contains(['\n', '\r']) {
        return AutoDecision::Copy(Reason::ExecutableTarget);
    }
    AutoDecision::Paste
}

/// `decide` for a Command result, which belongs in a text field: a focused
/// element that is known not to take text gets the clipboard instead.
pub fn decide_into_field(
    recorded: Option<&AppFocus>,
    probe: &FocusProbe,
    text: &str,
) -> AutoDecision {
    match decide(recorded, probe, text) {
        AutoDecision::Paste if probe.field == FieldProbe::NotEditable => {
            AutoDecision::Copy(super::Reason::ReadOnly)
        }
        other => other,
    }
}

/// What the paste target did with the posted Cmd+V. The transcript is published as a
/// pasteboard promise, so Jargon learns when it is actually read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receipt {
    /// Nothing read the pasteboard in time: the paste cannot be claimed.
    Missing,
    /// The pasteboard was read after the chord: the target took the paste.
    Read,
    /// Something read the transcript before the chord (a clipboard manager), which
    /// uses up the one receipt a promise gives. The paste was posted as before this
    /// existed, on a fixed delay; it is neither confirmed nor refuted.
    Unknowable,
}
impl Receipt {
    pub(crate) fn from_native(value: i32) -> Self {
        match value {
            1 => Self::Read,
            2 => Self::Unknowable,
            _ => Self::Missing,
        }
    }
}

/// What to do with the clipboard once the paste attempt is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Settle {
    /// Not ours any more: the user copied something meanwhile. Never write.
    Leave = 0,
    /// Put back what was on the clipboard before the dictation.
    Restore = 1,
    /// Leave the transcript there so the user can press Cmd+V.
    KeepTranscript = 2,
}

/// Pure clipboard rule for the end of a paste. A newer copy always wins. Otherwise
/// the earlier clipboard returns only when nothing was posted (the caller then falls
/// back to an explicit copy) or the paste was not left unread; an unread paste keeps
/// the transcript, because that clipboard is then the only place the words are.
pub fn settle(posted: bool, receipt: Receipt, owned: bool) -> Settle {
    if !owned {
        Settle::Leave
    } else if posted && receipt == Receipt::Missing {
        Settle::KeepTranscript
    } else {
        Settle::Restore
    }
}

/// What is on the clipboard after a posted paste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardAfter {
    /// The clipboard from before the dictation.
    Restored,
    /// The transcript, as an ordinary copy.
    Transcript,
    /// Something the user copied meanwhile; Jargon left it alone.
    NewerCopy,
}

/// Result of a posted Cmd+V.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PasteReport {
    pub receipt: Receipt,
    pub clipboard: ClipboardAfter,
}
impl PasteReport {
    pub fn outcome(&self) -> AutoOutcome {
        match (self.receipt, self.clipboard) {
            (Receipt::Read | Receipt::Unknowable, clipboard) => AutoOutcome::Pasted {
                clipboard_restored: clipboard == ClipboardAfter::Restored,
            },
            (Receipt::Missing, ClipboardAfter::Transcript) => AutoOutcome::Unconfirmed,
            // Unread, and the user's newer copy holds the clipboard: the words are in
            // neither place, so the draft stays in Jargon rather than being called copied.
            (Receipt::Missing, _) => AutoOutcome::Kept(Some(super::Reason::ClipboardChanged)),
        }
    }
}

/// Longest wait for the user to let go of the shortcut's modifiers before pasting.
pub const MODIFIER_WAIT: std::time::Duration = std::time::Duration::from_millis(600);
const MODIFIER_POLL: std::time::Duration = std::time::Duration::from_millis(2);

/// Waits, bounded by `MODIFIER_WAIT`, until no modifier is physically held, so a
/// synthesized Cmd+V does not arrive as Option+Cmd+V after an Option+Space or
/// Option+Command shortcut. Returns the modifiers still held at the deadline
/// (0 when released); the caller pastes either way and the chord releases those.
pub fn wait_for_modifier_release(
    mut held: impl FnMut() -> u8,
    mut sleep: impl FnMut(std::time::Duration),
) -> u8 {
    let mut waited = std::time::Duration::ZERO;
    loop {
        let mask = held();
        if mask == 0 || waited >= MODIFIER_WAIT {
            return mask;
        }
        sleep(MODIFIER_POLL);
        waited += MODIFIER_POLL;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoOutcome {
    /// Cmd+V was posted to the recorded app and the app read the pasteboard
    /// (or, with `Receipt::Unknowable`, could not be observed either way).
    Pasted { clipboard_restored: bool },
    /// Cmd+V was posted but nothing read the pasteboard. The draft is on the
    /// clipboard and the user is told to paste it, instead of a false "Inserted".
    Unconfirmed,
    /// Not pasted; the draft is on the clipboard.
    Copied(super::Reason),
    /// Not pasted and Copy also failed, or nothing to do; draft stays in review.
    Kept(Option<super::Reason>),
}

impl AutoOutcome {
    /// Short user-facing notice, or None when delivery was silent and successful.
    pub fn notice(&self) -> Option<&'static str> {
        use super::Reason;
        match self {
            Self::Pasted { .. } | Self::Kept(None) => None,
            Self::Unconfirmed => {
                Some("The app did not take the paste. Text copied to clipboard: press \u{2318}V.")
            }
            Self::Copied(Reason::SecureField) => {
                Some("Secure field: not pasted. Text copied to clipboard.")
            }
            Self::Copied(Reason::TargetChanged) => {
                Some("Focus changed apps: not pasted. Text copied to clipboard.")
            }
            Self::Copied(Reason::PermissionRequired) => {
                Some("Allow Jargon in Accessibility settings to paste. Text copied to clipboard.")
            }
            Self::Copied(Reason::ReadOnly) => {
                Some("No text field is focused: not pasted. Text copied to clipboard.")
            }
            Self::Copied(Reason::ExecutableTarget) => {
                Some("Multi-line text is not pasted into terminals. Text copied to clipboard.")
            }
            Self::Copied(_) => Some("Could not paste. Text copied to clipboard."),
            Self::Kept(Some(_)) => Some("Could not paste or copy. Open Jargon to review."),
        }
    }
}
