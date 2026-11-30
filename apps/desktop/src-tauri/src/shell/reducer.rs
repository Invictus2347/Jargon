//! What each dictation phase and key edge asks the runtime to do.
use super::ShellAction;
use crate::chord;
use jargon_domain::dictation::{CaptureMeter, DictationKey, DictationPhase};
use jargon_vault::ShortcutBehavior;
use std::time::Instant;
use tauri_plugin_global_shortcut::Shortcut;
pub(super) fn valid_meter(
    meter: &CaptureMeter,
    phase: &DictationPhase,
    session: Option<&DictationKey>,
    last: f64,
) -> bool {
    *phase == DictationPhase::Recording
        && session == Some(&meter.session)
        && meter.sequence.is_finite()
        && meter.sequence > last
        && meter.level.is_finite()
        && meter.elapsed_ms.is_finite()
}
pub(super) fn accept_snapshot(
    next: (u32, u32),
    current: (u32, u32),
    minimum_generation: u64,
) -> bool {
    u64::from(next.0) >= minimum_generation && next >= current
}
pub(super) fn active(phase: &DictationPhase) -> bool {
    matches!(
        phase,
        DictationPhase::RequestingPermission
            | DictationPhase::LoadingModel
            | DictationPhase::Arming
            | DictationPhase::Recording
            | DictationPhase::Transcribing
    )
}
/// What a toggle-style trigger (the shortcut in Toggle mode, an external verb)
/// does in this phase. Unlike the tray item it never cancels and never dead-ends:
/// a press while the microphone is still starting is a stop that the runtime
/// defers until audio exists, a press while transcribing is ignored instead of
/// discarding the result, and a draft parked in Ready is superseded by a new
/// dictation (the runtime keeps it retrievable as "Copy last transcript").
pub(super) fn shortcut_action(phase: &DictationPhase) -> Option<ShellAction> {
    match phase {
        DictationPhase::RequestingPermission
        | DictationPhase::LoadingModel
        | DictationPhase::Arming
        | DictationPhase::Recording => Some(ShellAction::Stop),
        DictationPhase::Transcribing => None,
        _ => Some(ShellAction::Start),
    }
}
/// What an external verb does in this phase: the shortcut's toggle. An outside
/// app can start or stop a recording but never discards one, and it never opens
/// the settings window.
/// There is no key to hold, so this acts like toggle mode whatever the
/// user's hold/toggle preference is.
pub(super) fn external_action(
    verb: crate::external::Verb,
    phase: &DictationPhase,
) -> Option<ShellAction> {
    use crate::external::Verb;
    match (verb, shortcut_action(phase)) {
        (Verb::Toggle, Some(action @ (ShellAction::Start | ShellAction::Stop)))
        | (Verb::Start, Some(action @ ShellAction::Start))
        | (Verb::Stop, Some(action @ ShellAction::Stop)) => Some(action),
        _ => None,
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryTrigger {
    Selected,
    Plain,
    Prompt,
    Command,
}
pub(super) fn trigger_for(
    id: u32,
    selected: Option<Shortcut>,
    contextual: Option<Shortcut>,
    modes: [Option<Shortcut>; 2],
) -> Option<EntryTrigger> {
    [selected, modes[0], modes[1], contextual]
        .into_iter()
        .zip([
            EntryTrigger::Selected,
            EntryTrigger::Plain,
            EntryTrigger::Prompt,
            EntryTrigger::Command,
        ])
        .find_map(|(key, trigger)| key.filter(|key| key.id() == id).map(|_| trigger))
}
/// What a key-tap edge does for its entry. A press and release go through the
/// same reducer as Carbon hotkeys (hold and toggle behave identically); a
/// cancellation (Option+Command+C, or J+K followed at once by more typing)
/// discards only what that very press started.
pub(super) fn tap_edge(
    keys: &mut EntryReducer,
    started: &mut [bool; 4],
    held_since: &mut Option<Instant>,
    trigger: EntryTrigger,
    edge: chord::Edge,
    phase: &DictationPhase,
) -> Option<ShellAction> {
    let index = trigger as usize;
    let owned = keys.owner == Some(trigger);
    match edge {
        chord::Edge::Pressed => {
            let action = keys.event(trigger, true, phase);
            started[index] = matches!(
                action,
                Some(
                    ShellAction::Start
                        | ShellAction::ContextualStart
                        | ShellAction::ModeStart(_)
                        | ShellAction::HeldStart { .. }
                        | ShellAction::HeldContextualStart(_)
                )
            );
            if keys.owner == Some(trigger) {
                *held_since = Some(Instant::now());
            }
            action
        }
        chord::Edge::Released => {
            let action = keys.event(trigger, false, phase);
            if owned {
                *held_since = None;
            }
            action
        }
        chord::Edge::Cancelled => {
            let action = (started[index] && owned).then_some(ShellAction::Cancel);
            if owned {
                keys.reset();
                *held_since = None;
            }
            started[index] = false;
            action
        }
    }
}
/// One physical key owns each press/release cycle, including startup before a
/// runtime snapshot arrives. Another key's release or repeat never stops it.
pub(super) struct EntryReducer {
    pub(super) reducer: KeyReducer,
    pub(super) owner: Option<EntryTrigger>,
    pub(super) down: [bool; 4],
    pub(super) cycle: u64,
}
impl EntryReducer {
    pub(super) fn new(behavior: ShortcutBehavior) -> Self {
        Self {
            reducer: KeyReducer::new(behavior),
            owner: None,
            down: [false; 4],
            cycle: 0,
        }
    }
    pub(super) fn reset(&mut self) {
        self.reducer.reset();
        self.owner = None;
        self.down = [false; 4];
    }
    pub(super) fn cancel(&mut self) {
        self.reducer.reset();
        self.owner = None;
    }
    pub(super) fn observe(&mut self, phase: &DictationPhase) {
        self.reducer.observe(phase);
    }
    pub(super) fn event(
        &mut self,
        trigger: EntryTrigger,
        pressed: bool,
        phase: &DictationPhase,
    ) -> Option<ShellAction> {
        let index = trigger as usize;
        if pressed && self.down[index] {
            return None;
        }
        self.down[index] = pressed;
        if pressed && self.owner.is_none() {
            self.owner = Some(trigger);
        }
        if self.owner != Some(trigger) {
            return None;
        }
        let action = self.reducer.event(pressed, phase);
        if !pressed {
            self.owner = None;
        }
        if self.reducer.behavior == ShortcutBehavior::Hold {
            match action {
                Some(ShellAction::Start) => {
                    self.cycle = self.cycle.checked_add(1)?;
                    if trigger == EntryTrigger::Command {
                        return Some(ShellAction::HeldContextualStart(self.cycle));
                    }
                    return Some(ShellAction::HeldStart {
                        cycle: self.cycle,
                        entry: match trigger {
                            EntryTrigger::Selected | EntryTrigger::Command => None,
                            EntryTrigger::Plain => {
                                Some(jargon_domain::session_entry::ModeEntry::Plain)
                            }
                            EntryTrigger::Prompt => {
                                Some(jargon_domain::session_entry::ModeEntry::Prompt)
                            }
                        },
                    });
                }
                Some(ShellAction::Stop) => return Some(ShellAction::HeldStop(self.cycle)),
                _ => {}
            }
        }
        match (action, trigger) {
            (Some(ShellAction::Start), EntryTrigger::Plain) => Some(ShellAction::ModeStart(
                jargon_domain::session_entry::ModeEntry::Plain,
            )),
            (Some(ShellAction::Start), EntryTrigger::Prompt) => Some(ShellAction::ModeStart(
                jargon_domain::session_entry::ModeEntry::Prompt,
            )),
            (Some(ShellAction::Start), EntryTrigger::Command) => Some(ShellAction::ContextualStart),
            (action, _) => action,
        }
    }
    pub(super) fn release_owner(&mut self, phase: &DictationPhase) -> Option<ShellAction> {
        self.owner.and_then(|owner| self.event(owner, false, phase))
    }
}
pub(super) struct KeyReducer {
    pub(super) behavior: ShortcutBehavior,
    pub(super) down: bool,
    pub(super) hold_owned: bool,
    pub(super) awaiting_start: bool,
}
impl KeyReducer {
    pub(super) fn new(behavior: ShortcutBehavior) -> Self {
        Self {
            behavior,
            down: false,
            hold_owned: false,
            awaiting_start: false,
        }
    }
    pub(super) fn reset(&mut self) {
        self.down = false;
        self.hold_owned = false;
        self.awaiting_start = false;
    }
    pub(super) fn observe(&mut self, phase: &DictationPhase) {
        if self.hold_owned {
            if active(phase) {
                self.awaiting_start = false;
            } else if !self.awaiting_start {
                self.hold_owned = false;
            }
        }
    }
    /// Hold-mode rule: key down starts, key up means "I am done talking".
    /// A release never discards. If the microphone is not live yet (permission,
    /// model load, arming, or the start snapshot has not even arrived), the
    /// runtime remembers the stop and applies it the moment recording begins
    /// (`DictationCoordinator::request_stop`), so a quick or early release, or a
    /// slow model load, still ends in a transcription. Only a deliberate cancel
    /// discards: Escape, or a chord that turned out to be part of another
    /// shortcut. A press always starts unless a session is already in flight;
    /// a draft parked in Ready is superseded, not a reason to do nothing.
    pub(super) fn event(&mut self, pressed: bool, phase: &DictationPhase) -> Option<ShellAction> {
        if pressed {
            if self.down {
                return None;
            }
            self.down = true;
            match self.behavior {
                ShortcutBehavior::Hold if !active(phase) => {
                    self.hold_owned = true;
                    self.awaiting_start = true;
                    Some(ShellAction::Start)
                }
                ShortcutBehavior::Toggle => shortcut_action(phase),
                _ => None,
            }
        } else {
            self.down = false;
            if self.hold_owned {
                self.hold_owned = false;
                self.awaiting_start = false;
                Some(ShellAction::Stop)
            } else {
                None
            }
        }
    }
}
