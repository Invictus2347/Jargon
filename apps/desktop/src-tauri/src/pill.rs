//! Recording pill state machine. Pure: the shell worker feeds it dictation
//! phases, delivery outcomes and clock ticks, and renders whatever `view()`
//! returns. The one rule it exists to guarantee: once dictation stops being
//! active, the pill reaches `Hidden` within `ACTION_MAX` without any user action.
use jargon_compose::Intent;
use jargon_domain::dictation::DictationPhase;
use jargon_domain::session_entry::ModeEntry;
use jargon_vault::{Mode, Preferences};
use std::time::{Duration, Instant};

/// Which of the three entry modes the current session belongs to. It picks the
/// bar color (white, blue, orange) and survives the whole session, including a
/// delivery that arrives after the session was dismissed. Native codes (the
/// `mode` argument of `jargon_shell_pill_render`) are fixed by `code()`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PillMode {
    /// Plain dictation: no rewrite. White bars.
    #[default]
    Dictate,
    /// Prompt entry, or Jargon mode with the Prompt intent. Blue bars.
    Prompt,
    /// Screen-aware Command (contextual) session. Orange bars.
    Command,
}

impl PillMode {
    pub fn code(self) -> i32 {
        match self {
            PillMode::Dictate => 0,
            PillMode::Prompt => 1,
            PillMode::Command => 2,
        }
    }
}

/// The pill mode of a session about to start, from what the runtime knows at
/// that moment: whether it is a contextual (Command) session, the explicit
/// Plain or Prompt shortcut entry, and the saved preferences. This is the single
/// source: tray, `jargon://` and in-app starts carry no entry, so they follow the
/// preferences exactly as the rewrite itself will.
pub fn session_mode(
    contextual: bool,
    entry: Option<ModeEntry>,
    preferences: &Preferences,
) -> PillMode {
    if contextual {
        return PillMode::Command;
    }
    let (mode, intent) = match entry {
        Some(ModeEntry::Plain) => (Mode::Dictate, preferences.output_intent),
        Some(ModeEntry::Prompt) => (Mode::Jargon, Intent::Prompt),
        None => (preferences.mode, preferences.output_intent),
    };
    if mode == Mode::Jargon && intent == Intent::Prompt {
        PillMode::Prompt
    } else {
        PillMode::Dictate
    }
}

/// On the pill while a model request carrying a window screenshot is in flight.
pub const SCREENSHOT_IN_FLIGHT: &str = "+ screenshot";
/// Appended to the delivery of a result whose request carried a window screenshot.
pub const SCREENSHOT_SENT: &str = "\u{b7} with screenshot";

/// What the runtime calls the reason a result was copied, not pasted: the app
/// that had focus is no longer the one the text was meant for.
const FOCUS_CHANGED: &str = "focus changed";
/// What the runtime calls a skipped rewrite that still pasted the spoken text.
const REWRITE_SKIPPED: &str = "rewrite skipped";
/// The pill's plain wording for those two notes.
const COPIED_FOCUS_CHANGED: &str = "Copied. Click where you want it and press \u{2318}V";
/// Shorter, so "with screenshot" is never cut off the end of the pill.
const COPIED_FOCUS_CHANGED_SHORT: &str = "Copied. Press \u{2318}V to paste";
const PASTED_AS_SPOKEN: &str = "Pasted as spoken (no rewrite)";

/// Longest an ordinary terminal flash stays on screen.
pub const FLASH_MAX: Duration = Duration::from_millis(1500);

/// A flash that asks the user to do something (press Cmd+V, allow Accessibility)
/// stays long enough to be read and acted on. Nothing outlasts this.
pub const ACTION_MAX: Duration = Duration::from_secs(4);

/// Backstop for the rewriting state; the runtime gives up on a rewrite sooner.
pub const REWRITE_MAX: Duration = Duration::from_secs(60);

/// What happened to the text after recognition, reported by the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// Pasted into the focused field (another app, or a Jargon field).
    Inserted,
    /// Pasted, with a short caveat ("rewrite skipped", "check changes").
    InsertedNote(&'static str),
    /// Not terminal: the transcript is being rewritten before delivery.
    Rewriting,
    /// A rewrite is waiting in Jargon for the user's Send.
    Review,
    /// A hotkey rewrite is prepared but this provider is not set to send on its
    /// own: it waits for the user's Send in Jargon. Asks for an action, so it
    /// stays up as long as any such prompt (`ACTION_MAX`) and no longer.
    AwaitingSend,
    /// On the clipboard instead; optional short reason.
    Copied(Option<&'static str>),
    /// On the clipboard, and the user has to act for the text to land.
    CopiedAction(&'static str),
    /// Neither pasted nor copied.
    Failed(&'static str),
    /// Not a failure and not a paste: where the text is now (Auto Prompt kept
    /// it in Jargon for Copy, or it waits for Send there).
    Notice(&'static str),
}

/// A brief terminal state shown before the pill hides itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flash {
    Inserted,
    InsertedNote(&'static str),
    Copied(Option<&'static str>),
    CopiedAction(&'static str),
    /// Draft kept for review in Jargon (Jargon mode, contextual sessions).
    Review,
    /// The rewrite request is ready and waits for the user's Send in Jargon.
    AwaitingSend,
    /// A short "where your text is" line, shown like Review.
    Notice(&'static str),
    Cancelled,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PillView {
    Hidden,
    /// Permission, model load or microphone start; optional short label.
    Starting(Option<&'static str>),
    Listening,
    Transcribing,
    /// Rewrite mode, between transcript and delivery. Ends with a delivery
    /// flash, a phase change, or `REWRITE_MAX`.
    Rewriting,
    Flash(Flash),
}

impl Flash {
    fn duration(&self) -> Duration {
        match self {
            Flash::Inserted => Duration::from_millis(1000),
            Flash::Cancelled => Duration::from_millis(900),
            Flash::Copied(None) => Duration::from_millis(1200),
            Flash::InsertedNote(_) | Flash::Copied(Some(_)) | Flash::Review | Flash::Error(_) => {
                FLASH_MAX
            }
            Flash::CopiedAction(_) | Flash::AwaitingSend | Flash::Notice(_) => ACTION_MAX,
        }
    }
}

impl PillView {
    /// (native kind, on-pill text) for `jargon_shell_pill_render`; kinds are
    /// numbered as in native/shell.m. Only a confirmed paste maps to kind 4
    /// (Inserted, the green success state); a clipboard fallback is kind 5.
    /// A bare "Inserted" sends no text so the native pill keeps its wave group
    /// and only recolors it; a note rides along as the label ("Inserted · note").
    pub fn native(&self) -> (i32, String) {
        match self {
            PillView::Hidden => (0, String::new()),
            PillView::Starting(label) => (1, label.unwrap_or_default().into()),
            PillView::Listening => (2, String::new()),
            PillView::Transcribing => (3, String::new()),
            PillView::Rewriting => (9, String::new()),
            PillView::Flash(Flash::Inserted) => (4, String::new()),
            PillView::Flash(Flash::InsertedNote(REWRITE_SKIPPED)) => (4, PASTED_AS_SPOKEN.into()),
            PillView::Flash(Flash::InsertedNote(note)) => (4, format!("Inserted \u{b7} {note}")),
            PillView::Flash(Flash::Copied(None)) => (5, "Copied".into()),
            PillView::Flash(Flash::Copied(Some(FOCUS_CHANGED))) => (5, COPIED_FOCUS_CHANGED.into()),
            PillView::Flash(Flash::Copied(Some(reason)) | Flash::CopiedAction(reason)) => {
                (5, format!("Copied \u{b7} {reason}"))
            }
            PillView::Flash(Flash::Review) => (6, "Review in Jargon".into()),
            PillView::Flash(Flash::AwaitingSend) => (6, "Waiting for your Send in Jargon".into()),
            PillView::Flash(Flash::Notice(text)) => (6, (*text).into()),
            PillView::Flash(Flash::Cancelled) => (7, "Cancelled".into()),
            PillView::Flash(Flash::Error(message)) => (8, message.clone()),
        }
    }
}

/// Short on-pill text for a failed dictation. Full messages stay in Jargon.
pub fn short_error(code: &str, message: &str) -> String {
    match code {
        "no_speech" => "No speech heard".into(),
        "microphone" | "microphone_denied" | "permission_denied" => "Microphone unavailable".into(),
        "model_required" => "Choose a speech model".into(),
        "busy" => "Jargon is busy".into(),
        // Command stopped before any model call; the full sentence is in Jargon's window.
        "context_vision" => "Needs a vision model".into(),
        "context_screen_recording" => "Allow Screen Recording".into(),
        _ => {
            let first = message.split(['.', '\n']).next().unwrap_or("").trim();
            if first.is_empty() || first.chars().count() > 34 {
                "Couldn't finish".into()
            } else {
                first.into()
            }
        }
    }
}

#[derive(Debug)]
pub struct Pill {
    view: PillView,
    phase: DictationPhase,
    until: Option<Instant>,
    /// Mode of the latest session. Sticky on purpose: a delivery can arrive after
    /// the session was dismissed and the pill hid, and still belongs to it.
    mode: PillMode,
    /// The session's prepared model request carries a window screenshot. Shown on the
    /// rewriting state and on the delivery, so a screenshot never leaves unannounced.
    screenshot: bool,
}

impl Default for Pill {
    fn default() -> Self {
        Self {
            view: PillView::Hidden,
            phase: DictationPhase::Idle,
            until: None,
            mode: PillMode::Dictate,
            screenshot: false,
        }
    }
}

impl Pill {
    pub fn view(&self) -> &PillView {
        &self.view
    }

    /// When the current view hides itself, so the worker can sleep until then.
    pub fn deadline(&self) -> Option<Instant> {
        self.until
    }

    /// Mode of the current (or just-finished) session.
    pub fn mode(&self) -> PillMode {
        self.mode
    }

    /// The runtime started a session. Sent before that session's first
    /// snapshot, so the pill never shows a session in the previous one's color.
    /// Hiding or resetting keeps it: a delivery after dismissal still needs it.
    pub fn set_mode(&mut self, mode: PillMode) {
        self.mode = mode;
        self.screenshot = false;
    }

    /// Whether the current session's prepared model request carries a window screenshot.
    pub fn set_screenshot(&mut self, screenshot: bool) {
        self.screenshot = screenshot;
    }

    /// (native kind, on-pill text) for `jargon_shell_pill_render`: the view, plus the
    /// screenshot mark while such a request is in flight and on the delivery it produced.
    pub fn native(&self) -> (i32, String) {
        let (kind, text) = self.view.native();
        if !self.screenshot {
            return (kind, text);
        }
        match &self.view {
            PillView::Rewriting => (kind, SCREENSHOT_IN_FLIGHT.into()),
            PillView::Flash(Flash::Inserted) => (kind, format!("Inserted {SCREENSHOT_SENT}")),
            PillView::Flash(Flash::Copied(Some(FOCUS_CHANGED))) => (
                kind,
                format!("{COPIED_FOCUS_CHANGED_SHORT} {SCREENSHOT_SENT}"),
            ),
            PillView::Flash(Flash::InsertedNote(_) | Flash::Copied(_) | Flash::CopiedAction(_)) => {
                (kind, format!("{text} {SCREENSHOT_SENT}"))
            }
            _ => (kind, text),
        }
    }

    fn flash(&mut self, flash: Flash, now: Instant) {
        self.until = Some(now + flash.duration());
        self.view = PillView::Flash(flash);
    }

    fn hide(&mut self) {
        self.until = None;
        self.view = PillView::Hidden;
    }

    /// A new dictation snapshot. `error` is (code, message) for Failed.
    pub fn phase(&mut self, phase: &DictationPhase, error: Option<(&str, &str)>, now: Instant) {
        let entered = *phase != self.phase;
        self.phase = phase.clone();
        match phase {
            DictationPhase::RequestingPermission => {
                self.until = None;
                self.view = PillView::Starting(Some("Allow microphone"));
            }
            DictationPhase::LoadingModel => {
                self.until = None;
                self.view = PillView::Starting(Some("Loading model"));
            }
            DictationPhase::Arming => {
                self.until = None;
                self.view = PillView::Starting(None);
            }
            DictationPhase::Recording => {
                self.until = None;
                self.view = PillView::Listening;
            }
            DictationPhase::Transcribing => {
                self.until = None;
                self.view = PillView::Transcribing;
            }
            // A delivery outcome reported first wins; a repeated snapshot never re-flashes.
            // A rewrite in progress owns the pill until it reports its outcome.
            DictationPhase::Ready if self.view == PillView::Rewriting => {}
            DictationPhase::Ready if entered && !self.flashing() => self.flash(Flash::Review, now),
            DictationPhase::Cancelled if entered && !self.flashing() => {
                self.flash(Flash::Cancelled, now)
            }
            DictationPhase::Failed if entered => {
                let (code, message) = error.unwrap_or(("", ""));
                self.flash(Flash::Error(short_error(code, message)), now);
            }
            DictationPhase::Ready | DictationPhase::Cancelled | DictationPhase::Failed => {}
            DictationPhase::Idle => {
                if !self.flashing() {
                    self.hide();
                }
            }
        }
    }

    /// The runtime finished delivering text. Shown even after the session was dismissed.
    pub fn delivered(&mut self, delivery: Delivery, now: Instant) {
        let flash = match delivery {
            Delivery::Rewriting => {
                self.until = Some(now + REWRITE_MAX);
                self.view = PillView::Rewriting;
                return;
            }
            Delivery::Review => Flash::Review,
            Delivery::AwaitingSend => Flash::AwaitingSend,
            Delivery::InsertedNote(note) => Flash::InsertedNote(note),
            Delivery::Inserted => Flash::Inserted,
            Delivery::Copied(reason) => Flash::Copied(reason),
            Delivery::CopiedAction(action) => Flash::CopiedAction(action),
            Delivery::Failed(message) => Flash::Error(message.into()),
            Delivery::Notice(text) => Flash::Notice(text),
        };
        self.flash(flash, now);
    }

    /// Clock tick from the worker loop. Returns true when the view changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.until.is_some_and(|until| now >= until) {
            self.hide();
            return true;
        }
        false
    }

    /// Privacy events, sleep, display change, quit: hide immediately.
    pub fn reset(&mut self) {
        self.hide();
        self.phase = DictationPhase::Idle;
    }

    fn flashing(&self) -> bool {
        matches!(self.view, PillView::Flash(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DictationPhase::*;

    const ALL: [DictationPhase; 9] = [
        Idle,
        RequestingPermission,
        LoadingModel,
        Arming,
        Recording,
        Transcribing,
        Ready,
        Cancelled,
        Failed,
    ];
    fn active(phase: &DictationPhase) -> bool {
        matches!(
            phase,
            RequestingPermission | LoadingModel | Arming | Recording | Transcribing
        )
    }
    fn deliveries() -> [Delivery; 8] {
        [
            Delivery::Inserted,
            Delivery::InsertedNote("rewrite skipped"),
            Delivery::Review,
            Delivery::AwaitingSend,
            Delivery::Copied(None),
            Delivery::Copied(Some("secure field")),
            Delivery::CopiedAction("press \u{2318}V"),
            Delivery::Failed("Couldn't paste or copy"),
        ]
    }
    fn settle(pill: &mut Pill, start: Instant) {
        // The shell ticks every 80ms; tick well past the longest flash.
        let mut now = start;
        while now <= start + ACTION_MAX + Duration::from_millis(200) {
            pill.tick(now);
            now += Duration::from_millis(80);
        }
    }

    /// A session that ends anywhere other than Idle must not keep the pill on
    /// screen. Every two-step path from every state, with and
    /// without a delivery outcome, ends hidden once the phase is no longer active,
    /// and no terminal state needs a click.
    #[test]
    fn every_terminal_path_reaches_hidden_without_user_action() {
        let t0 = Instant::now();
        for a in ALL {
            for b in ALL {
                for delivery in [None].into_iter().chain(deliveries().into_iter().map(Some)) {
                    let mut pill = Pill::default();
                    pill.phase(&Recording, None, t0);
                    pill.phase(&a, Some(("no_speech", "No speech.")), t0);
                    if let Some(d) = delivery.clone() {
                        pill.delivered(d, t0);
                    }
                    pill.phase(&b, Some(("x", "Something broke.")), t0);
                    settle(&mut pill, t0);
                    if active(&b) {
                        assert_ne!(
                            pill.view(),
                            &PillView::Hidden,
                            "{a:?} -> {b:?} hid while active"
                        );
                    } else {
                        assert_eq!(
                            pill.view(),
                            &PillView::Hidden,
                            "{a:?} -> {b:?} with {delivery:?} stuck"
                        );
                    }
                }
            }
        }
    }

    /// Rewrite mode: Ready arrives while the rewrite runs. The pill must keep
    /// showing work in progress, not send the user to the Jargon window.
    #[test]
    fn rewriting_holds_through_ready_then_shows_the_delivery() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(&Transcribing, None, t0);
        pill.delivered(Delivery::Rewriting, t0);
        pill.phase(&Ready, None, t0);
        pill.tick(t0 + FLASH_MAX * 2);
        assert_eq!(pill.view(), &PillView::Rewriting);
        pill.delivered(Delivery::InsertedNote("rewrite skipped"), t0);
        pill.phase(&Idle, None, t0);
        assert_eq!(
            pill.view(),
            &PillView::Flash(Flash::InsertedNote("rewrite skipped"))
        );
        settle(&mut pill, t0);
        assert_eq!(pill.view(), &PillView::Hidden);
    }

    #[test]
    fn rewriting_never_outlives_its_session_or_its_backstop() {
        let t0 = Instant::now();
        for end in [Idle, Cancelled, Failed] {
            let mut pill = Pill::default();
            pill.phase(&Ready, None, t0);
            pill.delivered(Delivery::Rewriting, t0);
            pill.phase(&end, Some(("x", "Something broke.")), t0);
            settle(&mut pill, t0);
            assert_eq!(pill.view(), &PillView::Hidden, "{end:?} left it up");
        }
        // The runtime never reported back: the pill still hides by itself.
        let mut pill = Pill::default();
        pill.delivered(Delivery::Rewriting, t0);
        pill.phase(&Ready, None, t0);
        assert!(pill.tick(t0 + REWRITE_MAX));
        assert_eq!(pill.view(), &PillView::Hidden);
        // Parked for the user's Send: say where the draft is, then hide.
        pill.delivered(Delivery::Rewriting, t0);
        pill.delivered(Delivery::Review, t0);
        assert_eq!(pill.view(), &PillView::Flash(Flash::Review));
    }

    /// A hotkey rewrite waiting for the user's Send is announced for as long as an
    /// action prompt is, then the pill hides like every other state; the draft
    /// itself stays in Jargon.
    #[test]
    fn a_rewrite_waiting_for_send_says_so_long_enough_to_read_then_hides() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(&Ready, None, t0);
        pill.delivered(Delivery::Rewriting, t0);
        pill.delivered(Delivery::AwaitingSend, t0);
        assert_eq!(pill.view(), &PillView::Flash(Flash::AwaitingSend));
        // Still readable well past an ordinary flash, and republished Ready
        // snapshots neither replace it nor restart its timer.
        for i in 1..=30 {
            let now = t0 + Duration::from_millis(80 * i);
            pill.phase(&Ready, None, now);
            pill.tick(now);
        }
        assert_eq!(pill.view(), &PillView::Flash(Flash::AwaitingSend));
        assert!(pill.tick(t0 + ACTION_MAX));
        assert_eq!(pill.view(), &PillView::Hidden);
    }

    #[test]
    fn stuck_ready_review_now_flashes_then_hides() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(&Transcribing, None, t0);
        pill.phase(&Ready, None, t0);
        assert_eq!(pill.view(), &PillView::Flash(Flash::Review));
        // Republished Ready snapshots must not restart the timer forever.
        for i in 1..=40 {
            let now = t0 + Duration::from_millis(80 * i);
            pill.phase(&Ready, None, now);
            pill.tick(now);
        }
        assert_eq!(pill.view(), &PillView::Hidden);
    }

    #[test]
    fn fast_path_shows_inserted_not_review_and_idle_does_not_cut_it_short() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(&Recording, None, t0);
        pill.phase(&Transcribing, None, t0);
        // Runtime reports delivery before dismissing the session to Idle.
        pill.delivered(Delivery::Inserted, t0);
        pill.phase(&Idle, None, t0);
        assert_eq!(pill.view(), &PillView::Flash(Flash::Inserted));
        assert!(!pill.tick(t0 + Duration::from_millis(500)));
        assert!(pill.tick(t0 + Duration::from_millis(1000)));
        assert_eq!(pill.view(), &PillView::Hidden);
    }

    /// A short flash of "Copied · allow Accessibility to paste" reads as "nothing
    /// happened". A message the user must act on outlasts every other flash,
    /// and still hides by itself.
    #[test]
    fn a_copy_the_user_must_act_on_stays_readable_then_hides() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(&Transcribing, None, t0);
        pill.delivered(Delivery::CopiedAction("allow Accessibility to paste"), t0);
        pill.phase(&Idle, None, t0);
        assert!(!pill.tick(t0 + FLASH_MAX * 2), "gone before it can be read");
        assert_eq!(
            pill.view(),
            &PillView::Flash(Flash::CopiedAction("allow Accessibility to paste"))
        );
        assert!(pill.tick(t0 + ACTION_MAX));
        assert_eq!(pill.view(), &PillView::Hidden);
    }

    #[test]
    fn errors_and_no_speech_flash_a_short_message_then_hide() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(&Transcribing, None, t0);
        pill.phase(
            &Failed,
            Some((
                "no_speech",
                "No speech was recognized. Check the microphone and try again.",
            )),
            t0,
        );
        assert_eq!(
            pill.view(),
            &PillView::Flash(Flash::Error("No speech heard".into()))
        );
        pill.tick(t0 + FLASH_MAX);
        assert_eq!(pill.view(), &PillView::Hidden);
        // A later republish of the same Failed state stays hidden.
        pill.phase(&Failed, Some(("no_speech", "")), t0 + FLASH_MAX * 2);
        assert_eq!(pill.view(), &PillView::Hidden);
    }

    /// A Command stopped for want of a vision model shows the error state on the pill (the red
    /// error flash, never the green delivered one) and nothing is delivered.
    #[test]
    fn a_command_that_needs_a_vision_model_flashes_the_error_never_a_delivery() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.phase(
            &Failed,
            Some((
                "context_vision",
                "Please select a vision-capable model to use this capability.",
            )),
            t0,
        );
        assert_eq!(
            pill.view(),
            &PillView::Flash(Flash::Error("Needs a vision model".into()))
        );
        assert_eq!(pill.view().native().0, 8, "the error flash, not a success");
        assert!(!matches!(
            pill.view(),
            PillView::Flash(Flash::Inserted | Flash::InsertedNote(_) | Flash::Copied(_))
        ));
    }

    #[test]
    fn a_new_recording_replaces_any_flash_immediately() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.delivered(Delivery::Copied(None), t0);
        pill.phase(&Recording, None, t0);
        assert_eq!(pill.view(), &PillView::Listening);
        pill.tick(t0 + FLASH_MAX * 2);
        assert_eq!(
            pill.view(),
            &PillView::Listening,
            "flash timer must not hide a live recording"
        );
    }

    /// Green is the confirmed paste and nothing else: Inserted and Copied are
    /// distinct native kinds, and no failure or fallback maps to the success kind.
    #[test]
    fn only_a_confirmed_paste_maps_to_the_success_kind() {
        const INSERTED: i32 = 4;
        assert_eq!(
            [PillMode::Dictate, PillMode::Prompt, PillMode::Command].map(PillMode::code),
            [0, 1, 2]
        );
        let t0 = Instant::now();
        let kind = |d: Delivery| {
            let mut pill = Pill::default();
            pill.delivered(d, t0);
            pill.view().native().0
        };
        assert_eq!(kind(Delivery::Inserted), INSERTED);
        assert_eq!(kind(Delivery::InsertedNote("rewrite skipped")), INSERTED);
        for d in [
            Delivery::Copied(None),
            Delivery::Copied(Some("focus changed")),
            Delivery::CopiedAction("press \u{2318}V"),
            Delivery::Review,
            Delivery::AwaitingSend,
            Delivery::Failed("Couldn't paste or copy"),
            Delivery::Notice("Prompt ready to copy in Jargon"),
            Delivery::Rewriting,
        ] {
            assert_ne!(kind(d.clone()), INSERTED, "{d:?} must not show success");
        }
        assert_eq!(PillView::Flash(Flash::Copied(None)).native().0, 5);
        assert_eq!(
            PillView::Flash(Flash::CopiedAction("press \u{2318}V"))
                .native()
                .0,
            5
        );
        assert_eq!(PillView::Flash(Flash::Cancelled).native().0, 7);
        assert_eq!(PillView::Flash(Flash::Error("x".into())).native().0, 8);
        // Model work is its own kind, not Transcribing.
        assert_eq!(PillView::Rewriting.native(), (9, String::new()));
        assert_eq!(PillView::Transcribing.native(), (3, String::new()));
        // A bare paste carries no label (the wave group stays); a note rides along.
        assert_eq!(
            PillView::Flash(Flash::Inserted).native(),
            (4, String::new())
        );
        assert_eq!(
            PillView::Flash(Flash::InsertedNote("rewrite skipped")).native(),
            (4, "Pasted as spoken (no rewrite)".into())
        );
        assert_eq!(
            PillView::Flash(Flash::Copied(Some("focus changed"))).native(),
            (
                5,
                "Copied. Click where you want it and press \u{2318}V".into()
            )
        );
        // Any other note keeps its own words.
        assert_eq!(
            PillView::Flash(Flash::InsertedNote("check changes")).native(),
            (4, "Inserted \u{b7} check changes".into())
        );
    }

    /// A request carrying a screenshot is marked while it is in flight, and its delivery,
    /// pasted or copied, says so. Without one nothing changes, and a new session starts clean.
    #[test]
    fn a_request_with_a_screenshot_is_marked_in_flight_and_on_its_delivery() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        pill.set_mode(PillMode::Command);
        pill.delivered(Delivery::Rewriting, t0);
        assert_eq!(pill.native(), (9, String::new()));
        pill.set_screenshot(true);
        assert_eq!(pill.native(), (9, "+ screenshot".into()));
        for (delivery, label) in [
            (Delivery::Inserted, "Inserted \u{b7} with screenshot"),
            (
                Delivery::InsertedNote("check changes"),
                "Inserted \u{b7} check changes \u{b7} with screenshot",
            ),
            (Delivery::Copied(None), "Copied \u{b7} with screenshot"),
            (
                Delivery::Copied(Some("focus changed")),
                "Copied. Press \u{2318}V to paste \u{b7} with screenshot",
            ),
            (
                Delivery::CopiedAction("press \u{2318}V"),
                "Copied \u{b7} press \u{2318}V \u{b7} with screenshot",
            ),
        ] {
            pill.delivered(delivery.clone(), t0);
            assert_eq!(pill.native().1, label, "{delivery:?}");
        }
        pill.set_mode(PillMode::Command);
        pill.delivered(Delivery::Inserted, t0);
        assert_eq!(
            pill.native(),
            (4, String::new()),
            "a new session starts clean"
        );
    }

    fn prefs(mode: Mode, intent: Intent) -> Preferences {
        Preferences {
            mode,
            output_intent: intent,
            ..Default::default()
        }
    }

    /// The mode comes from what the runtime knows about the session, never from
    /// which key was pressed: Command from the contextual session, Prompt from the
    /// Prompt entry (or a Jargon-mode Prompt intent started from the tray, the URL
    /// scheme or in the app), everything else is plain dictation.
    #[test]
    fn session_mode_follows_the_session_entry_not_the_key() {
        use ModeEntry::{Plain, Prompt};
        let dictate = prefs(Mode::Dictate, Intent::FluentWriting);
        let jargon_prompt = prefs(Mode::Jargon, Intent::Prompt);
        let jargon_fluent = prefs(Mode::Jargon, Intent::FluentWriting);
        assert_eq!(session_mode(true, None, &dictate), PillMode::Command);
        // Command wins even if the saved mode is Prompt.
        assert_eq!(session_mode(true, None, &jargon_prompt), PillMode::Command);
        assert_eq!(
            session_mode(false, Some(Prompt), &dictate),
            PillMode::Prompt
        );
        assert_eq!(
            session_mode(false, Some(Plain), &jargon_prompt),
            PillMode::Dictate
        );
        assert_eq!(
            session_mode(false, Some(Plain), &dictate),
            PillMode::Dictate
        );
        // No entry: tray, jargon:// and in-app starts follow the saved mode.
        assert_eq!(session_mode(false, None, &dictate), PillMode::Dictate);
        assert_eq!(session_mode(false, None, &jargon_prompt), PillMode::Prompt);
        // Jargon mode with another intent rewrites, but it is not a Prompt session.
        assert_eq!(session_mode(false, None, &jargon_fluent), PillMode::Dictate);
        // Prompt intent without Jargon mode never rewrites, so it stays plain.
        assert_eq!(
            session_mode(false, None, &prefs(Mode::Dictate, Intent::Prompt)),
            PillMode::Dictate
        );
    }

    /// The mode set at session start rides through every state of that session,
    /// including a delivery that lands after the session was dismissed to Idle,
    /// and only the next session replaces it.
    #[test]
    fn the_session_mode_survives_listening_rewriting_and_a_late_delivery() {
        let t0 = Instant::now();
        let mut pill = Pill::default();
        assert_eq!(pill.mode(), PillMode::Dictate);
        pill.set_mode(PillMode::Command);
        for step in [Arming, Recording, Transcribing] {
            pill.phase(&step, None, t0);
            assert_eq!(pill.mode(), PillMode::Command);
        }
        pill.delivered(Delivery::Rewriting, t0);
        assert_eq!(pill.view(), &PillView::Rewriting);
        assert_eq!(pill.mode(), PillMode::Command);
        pill.phase(&Idle, None, t0);
        pill.delivered(Delivery::Inserted, t0);
        assert_eq!(pill.view(), &PillView::Flash(Flash::Inserted));
        assert_eq!(pill.mode(), PillMode::Command);
        settle(&mut pill, t0);
        assert_eq!(pill.view(), &PillView::Hidden);
        assert_eq!(pill.mode(), PillMode::Command, "hiding keeps the mode");
        pill.reset();
        assert_eq!(pill.mode(), PillMode::Command, "reset keeps it too");
        pill.set_mode(PillMode::Prompt);
        assert_eq!(pill.mode(), PillMode::Prompt);
    }

    /// Only a confirmed paste is a success. A clipboard fallback or a failure
    /// must never produce the Inserted flash that the native pill turns green.
    #[test]
    fn only_inserted_outcomes_are_success_flashes() {
        let t0 = Instant::now();
        for (delivery, success) in [
            (Delivery::Inserted, true),
            (Delivery::InsertedNote("rewrite skipped"), true),
            (Delivery::Copied(None), false),
            (Delivery::Copied(Some("focus changed")), false),
            (Delivery::CopiedAction("press \u{2318}V"), false),
            (Delivery::Review, false),
            (Delivery::AwaitingSend, false),
            (Delivery::Failed("Couldn't paste or copy"), false),
            (Delivery::Notice("Prompt ready to copy in Jargon"), false),
        ] {
            let mut pill = Pill::default();
            pill.set_mode(PillMode::Prompt);
            pill.delivered(Delivery::Rewriting, t0);
            pill.delivered(delivery.clone(), t0);
            let inserted = matches!(
                pill.view(),
                PillView::Flash(Flash::Inserted | Flash::InsertedNote(_))
            );
            assert_eq!(inserted, success, "{delivery:?}");
        }
    }

    #[test]
    fn short_errors_fit_the_pill() {
        assert_eq!(
            short_error(
                "model_required",
                "Choose and download a speech model in Models first."
            ),
            "Choose a speech model"
        );
        assert_eq!(
            short_error("other", "Recording cancelled."),
            "Recording cancelled"
        );
        assert_eq!(
            short_error(
                "other",
                "The recognition result exceeded the text limit and more words follow."
            ),
            "Couldn't finish"
        );
    }
}
