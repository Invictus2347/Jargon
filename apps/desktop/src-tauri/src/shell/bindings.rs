//! Shortcut parsing, the Carbon registration ledger, key-tap slots and the
//! register-before-release switch with its rollback.
use super::reducer::EntryTrigger;
use super::{LoginItemStatus, ShellStatus};
use crate::keys;
use jargon_vault::Preferences;
use std::str::FromStr;
use tauri_plugin_global_shortcut::Shortcut;
/// Why a shortcut the key tap watches is not active. Carbon shortcuts never
/// need this; these do, because only Accessibility lets Jargon see the keys.
pub(super) fn tap_inactive(name: &str, accelerator: &str, trusted: bool) -> String {
    let keys = crate::shortcut_label::display(accelerator);
    if !cfg!(target_os = "macos") {
        format!("{name} shortcut ({keys}) is only available on macOS.")
    } else if trusted {
        format!("{name} shortcut ({keys}) is not active: macOS did not let Jargon watch the keyboard. Turn Accessibility off and on again for Jargon in System Settings.")
    } else {
        format!("{name} shortcut ({keys}) is not active until you allow Accessibility: macOS only shows Jargon these keys with it. Allow it in Setup health.")
    }
}
/// Report each tap slot as active, or not active with the reason. Applied after
/// the Carbon status, so it owns exactly the slots the key tap watches.
/// An uncertain Carbon release (see EntryRegistrations) stays the headline
/// error whatever the tap reports, until restart.
pub(super) fn apply_tap_status(
    status: &mut ShellStatus,
    taps: &TapSlots,
    live: bool,
    trusted: bool,
    fault: Option<String>,
) {
    let mut mode_errors = vec![];
    for (slot, entry) in taps.iter().enumerate() {
        let Some((_, accelerator)) = entry else {
            continue;
        };
        let error = (!live).then(|| tap_inactive(SLOT_NAMES[slot], accelerator, trusted));
        match slot {
            0 => {
                status.shortcut_registered = live;
                status.shortcut_error = error;
            }
            1 | 2 => {
                if slot == 1 {
                    status.plain_shortcut_registered = live;
                } else {
                    status.prompt_shortcut_registered = live;
                }
                mode_errors.extend(error);
            }
            _ => {
                status.contextual_shortcut_registered = live;
                status.contextual_shortcut_error = error;
            }
        }
    }
    // Plain and Prompt share one error line with Carbon refusals: replace
    // this function's earlier reasons instead of repeating them on a retry.
    let mut prior = status.mode_shortcut_error.take().unwrap_or_default();
    for (slot, entry) in taps
        .iter()
        .enumerate()
        .filter(|(slot, _)| matches!(slot, 1 | 2))
    {
        if let Some((_, accelerator)) = entry {
            for trusted in [true, false] {
                prior = prior.replace(&tap_inactive(SLOT_NAMES[slot], accelerator, trusted), "");
            }
        }
    }
    let joined = std::iter::once(prior.trim().to_string())
        .chain(mode_errors)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    status.mode_shortcut_error = (!joined.is_empty()).then_some(joined.replace("  ", " "));
    if let Some(fault) = fault {
        status.shortcut_error = Some(fault);
    }
}
pub(super) type EntryBindings = [Option<Shortcut>; 4];

/// The shell worker owns this ledger. Native unregister may discard its handle
/// before returning an error, so uncertain identities are never touched again.
#[derive(Default)]
pub(super) struct EntryRegistrations {
    pub(super) live: Vec<Shortcut>,
    pub(super) faults: Vec<(u32, String)>,
}
impl EntryRegistrations {
    pub(super) fn fault(&self, key: Shortcut) -> Option<String> {
        self.faults
            .iter()
            .find(|(id, _)| *id == key.id())
            .map(|(_, error)| error.clone())
    }
    pub(super) fn fault_message(&self) -> Option<String> {
        (!self.faults.is_empty()).then(|| {
            self.faults
                .iter()
                .map(|(_, error)| error.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
    }
    pub(super) fn register(
        &mut self,
        key: Shortcut,
        register: &impl Fn(Shortcut) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some(error) = self.fault(key) {
            return Err(error);
        }
        if self.live.iter().any(|live| live.id() == key.id()) {
            return Ok(());
        }
        register(key)?;
        self.live.push(key);
        Ok(())
    }
    pub(super) fn unregister(
        &mut self,
        key: Shortcut,
        unregister: &impl Fn(Shortcut) -> Result<(), String>,
    ) -> Result<(), String> {
        if let Some(error) = self.fault(key) {
            return Err(error);
        }
        if !self.live.iter().any(|live| live.id() == key.id()) {
            return Ok(());
        }
        self.live.retain(|live| live.id() != key.id());
        if let Err(error) = unregister(key) {
            let error = format!(
                "{error} Its registration is uncertain. Restart Jargon before changing shortcuts."
            );
            self.faults.push((key.id(), error.clone()));
            return Err(error);
        }
        Ok(())
    }
    pub(super) fn reconcile(&self, slots: &mut EntryBindings) {
        for slot in slots {
            if slot.is_some_and(|key| !self.live.iter().any(|live| live.id() == key.id())) {
                *slot = None;
            }
        }
    }
}

/// Rebuild dispatch and displayed health from confirmed ownership after every
/// configure outcome, including a rollback whose re-registration was refused.
/// Covers Carbon slots only; apply_tap_status then reports the tap slots.
pub(super) fn reconcile_entry_status(
    entries: &EntryRegistrations,
    slots: &mut EntryBindings,
    status: &mut ShellStatus,
    error: Option<&str>,
) {
    let wanted = *slots;
    entries.reconcile(slots);
    status.shortcut_registered = slots[0].is_some();
    status.contextual_shortcut_registered = slots[1].is_some();
    status.plain_shortcut_registered = slots[2].is_some();
    status.prompt_shortcut_registered = slots[3].is_some();
    if let Some(error) = error {
        if !status.shortcut_registered {
            status.shortcut_error = Some(error.into());
        }
        if wanted[1].is_some() && slots[1].is_none() {
            status.contextual_shortcut_error = Some(error.into());
        }
        if (wanted[2].is_some() && slots[2].is_none())
            || (wanted[3].is_some() && slots[3].is_none())
        {
            status.mode_shortcut_error = Some(error.into());
        }
    }
    if let Some(fault) = entries.fault_message() {
        status.shortcut_error = Some(fault);
    }
}

/// The Carbon hotkeys the saved preferences want, in EntryBindings order
/// (dictation, command, plain, prompt). A slot the key tap watches is None.
pub(super) fn parse_entry_bindings(prefs: &Preferences) -> Result<EntryBindings, String> {
    let carbon = |binding: Option<Binding>| binding.and_then(|b| b.carbon);
    let [plain, prompt] = parse_modes(prefs)?;
    Ok([
        parse_dictation(prefs)?.carbon,
        carbon(parse_contextual(prefs)?),
        carbon(plain),
        carbon(prompt),
    ])
}

/// A failed native release is uncertain: exclude its key from dispatch and
/// retain the fault separately so neither recorder recovery nor configure retries it.
pub(super) fn release_capture_bindings(
    live: &mut EntryBindings,
    unregister: &impl Fn(usize, Shortcut) -> Result<(), String>,
) -> Vec<(usize, String)> {
    let mut failures = vec![];
    for (slot, entry) in live.iter_mut().enumerate() {
        let Some(key) = *entry else { continue };
        if let Err(error) = unregister(slot, key) {
            failures.push((slot, error));
        }
        *entry = None;
    }
    failures
}

/// Restore independently: a collision must not lose another working shortcut.
/// Refused registrations stay absent so a later restore/configure retries them.
/// Uncertain releases remain quarantined until restart.
pub(super) fn restore_capture_bindings(
    live: &mut EntryBindings,
    wanted: EntryBindings,
    register: &impl Fn(usize, Shortcut) -> Result<(), String>,
) -> Vec<(usize, String)> {
    let mut failures = vec![];
    for (slot, entry) in live.iter_mut().enumerate() {
        if entry.is_some() {
            continue;
        }
        let Some(key) = wanted[slot] else { continue };
        match register(slot, key) {
            Ok(()) => *entry = Some(key),
            Err(error) => failures.push((slot, error)),
        }
    }
    failures
}

pub(super) fn update_capture_status(
    status: &mut ShellStatus,
    live: &EntryBindings,
    failures: &[(usize, String)],
) {
    status.shortcut_registered = live[0].is_some();
    // Preserve an existing error for a tap shortcut still awaiting Accessibility;
    // activate_taps reports the tap slots after this.
    if status.shortcut_registered || failures.iter().any(|(slot, _)| *slot == 0) {
        status.shortcut_error = None;
    }
    status.contextual_shortcut_registered = live[1].is_some();
    status.plain_shortcut_registered = live[2].is_some();
    status.prompt_shortcut_registered = live[3].is_some();
    status.contextual_shortcut_error = None;
    status.mode_shortcut_error = None;
    for (slot, error) in failures {
        let field = match slot {
            0 => &mut status.shortcut_error,
            1 => &mut status.contextual_shortcut_error,
            _ => &mut status.mode_shortcut_error,
        };
        *field = Some(match field.take() {
            Some(prior) if prior != *error => format!("{prior} {error}"),
            _ => error.clone(),
        });
    }
}

/// The refusal that must fail a configure: only an explicit edit that changed
/// the refused shortcut itself. A refusal of an already-stored key is reported
/// on General but never blocks an unrelated save.
pub(super) fn blocking_failure<'a>(
    explicit: bool,
    changed: &[bool; 3],
    failures: &'a [(usize, String)],
) -> Option<&'a String> {
    if !explicit {
        return None;
    }
    failures
        .iter()
        .find(|(slot, _)| changed[*slot])
        .map(|(_, error)| error)
}
/// Registers the optional Command, Plain and Prompt keys (slots 0, 1, 2) one by
/// one. Returns the keys that are live (a refused slot becomes None), each
/// refusal with its slot, and the keys registered by this call.
pub(super) type OptionalRegistration = ([Option<Shortcut>; 3], Vec<(usize, String)>, Vec<Shortcut>);
pub(super) fn register_optional(
    wanted: [Option<Shortcut>; 3],
    old: &[Shortcut],
    register: &impl Fn(Shortcut) -> Result<(), String>,
) -> OptionalRegistration {
    let mut live = wanted;
    let mut failures = vec![];
    let mut added = vec![];
    for (slot, entry) in live.iter_mut().enumerate() {
        let Some(key) = *entry else { continue };
        if old.iter().any(|prior| prior.id() == key.id()) {
            continue;
        }
        match register(key) {
            Ok(()) => added.push(key),
            Err(error) => {
                *entry = None;
                failures.push((slot, error));
            }
        }
    }
    (live, failures, added)
}
/// Register all new keys before releasing old keys, so collisions preserve usable bindings.
pub(super) fn switch_bindings(
    old: &[Shortcut],
    new: &[Shortcut],
    register: &impl Fn(Shortcut) -> Result<(), String>,
    unregister: &impl Fn(Shortcut) -> Result<(), String>,
) -> Result<(), String> {
    let mut added = vec![];
    for key in new
        .iter()
        .filter(|key| !old.iter().any(|prior| prior.id() == key.id()))
    {
        if let Err(error) = register(*key) {
            let mut rollback_failed = false;
            for added in added {
                rollback_failed |= unregister(added).is_err();
            }
            return Err(if rollback_failed {
                format!("{error} Shortcut rollback was incomplete; restart Jargon before changing bindings.")
            } else {
                error
            });
        }
        added.push(*key);
    }
    let mut removed = vec![];
    for key in old
        .iter()
        .filter(|key| !new.iter().any(|next| next.id() == key.id()))
    {
        if let Err(error) = unregister(*key) {
            let mut rollback_failed = false;
            for removed in removed {
                rollback_failed |= register(removed).is_err();
            }
            for added in added {
                rollback_failed |= unregister(added).is_err();
            }
            return Err(if rollback_failed {
                format!("{error} Shortcut rollback was incomplete; restart Jargon before changing bindings.")
            } else {
                error
            });
        }
        removed.push(*key);
    }
    Ok(())
}
pub(super) fn should_change_login(
    explicit: bool,
    previous: bool,
    next: bool,
    actual: LoginItemStatus,
) -> bool {
    previous != next || (!explicit && next && actual == LoginItemStatus::NotRegistered)
}
/// One entry shortcut: the physical keys, and the Carbon hotkey when Carbon
/// can express it (the key tap watches the rest).
#[derive(Debug, Clone)]
pub(super) struct Binding {
    pub(super) combo: keys::Combo,
    pub(super) carbon: Option<Shortcut>,
}
impl Binding {
    pub(super) fn id(&self) -> Option<u32> {
        self.carbon.map(|key| key.id())
    }
}
/// Per entry slot (dictation, plain, prompt, command): the combo the key tap
/// watches and its stored text, when that slot is not a Carbon hotkey.
pub(super) type TapSlots = [Option<(keys::Combo, String)>; 4];
pub(super) const SLOT_NAMES: [&str; 4] = ["Dictation", "Extra Dictation", "Prompt", "Command"];
pub(super) const TRIGGERS: [EntryTrigger; 4] = [
    EntryTrigger::Selected,
    EntryTrigger::Plain,
    EntryTrigger::Prompt,
    EntryTrigger::Command,
];
pub(super) fn parse_entry(value: &str, invalid: &str) -> Result<Binding, String> {
    let combo = keys::parse(value).ok_or_else(|| invalid.to_string())?;
    let carbon = combo.carbon();
    Ok(Binding { combo, carbon })
}
/// Message for a hotkey the OS refused. It names the shortcut (and shows its
/// keycaps) because the UI lists this text verbatim and the user must know
/// which of the three failed. `name` is None only for a rollback re-register.
pub(super) fn registration_failure(name: Option<&str>, accelerator: Option<&str>) -> String {
    let subject = match (name, accelerator) {
        (Some(name), Some(keys)) => {
            format!("{name} shortcut ({})", crate::shortcut_label::display(keys))
        }
        (Some(name), None) => format!("{name} shortcut"),
        _ => "A shortcut".into(),
    };
    format!(
        "{subject} could not be registered. Another app may already use it. Choose another combination in Settings; the menu remains available."
    )
}
pub(super) fn invalid_entry(name: &str) -> String {
    format!(
        "Choose a {name} shortcut of two keys pressed together, such as {}, {} or {}.",
        crate::shortcut_label::display("Control+Shift+Space"),
        crate::shortcut_label::display("RightAlt+RightSuper"),
        crate::shortcut_label::display("J+K")
    )
}
pub(super) fn parse_dictation(prefs: &Preferences) -> Result<Binding, String> {
    parse_entry(&prefs.dictation_shortcut, &invalid_entry("Dictation"))
}
/// Hotkey id of the dictation shortcut; None for a tap shortcut.
pub(super) fn dictation_id(prefs: &Preferences) -> Result<Option<u32>, String> {
    Ok(parse_dictation(prefs)?.id())
}
pub(super) fn parse_cancel(prefs: &Preferences) -> Result<Shortcut, String> {
    let key = Shortcut::from_str(&prefs.cancel_shortcut)
        .map_err(|_| "The cancellation shortcut is invalid.".to_string())?;
    if dictation_id(prefs).map_err(|_| "The dictation shortcut is invalid.")? == Some(key.id()) {
        return Err("Dictation and cancellation shortcuts must be different.".into());
    }
    Ok(key)
}
pub(super) fn parse_contextual(prefs: &Preferences) -> Result<Option<Binding>, String> {
    let Some(value) = &prefs.contextual_shortcut else {
        return Ok(None);
    };
    let binding = parse_entry(value, &invalid_entry("Command"))?;
    let cancel = parse_cancel(prefs)?.id();
    if parse_dictation(prefs)?.combo.overlaps(&binding.combo) || binding.id() == Some(cancel) {
        return Err("Contextual, dictation and cancellation shortcuts must be different.".into());
    }
    Ok(Some(binding))
}
/// Parse every optional mode entry before any OS binding changes. Physical
/// overlap catches aliases, modifier order and a side-specific key that a
/// generic one would also fire for, across all five shortcuts.
pub(super) fn parse_modes(prefs: &Preferences) -> Result<[Option<Binding>; 2], String> {
    let cancel = parse_cancel(prefs)?.id();
    let mut taken: Vec<keys::Combo> = std::iter::once(parse_dictation(prefs)?)
        .chain(parse_contextual(prefs)?)
        .map(|b| b.combo)
        .collect();
    let mut result = [None, None];
    for (index, value) in [&prefs.plain_shortcut, &prefs.prompt_shortcut]
        .into_iter()
        .enumerate()
    {
        if let Some(value) = value {
            let binding = parse_entry(value, &invalid_entry(SLOT_NAMES[index + 1]))?;
            if binding.id() == Some(cancel) || taken.iter().any(|c| c.overlaps(&binding.combo)) {
                return Err("Dictation, plain, Prompt, contextual and cancellation shortcuts must be different.".into());
            }
            taken.push(binding.combo.clone());
            result[index] = Some(binding);
        }
    }
    Ok(result)
}
