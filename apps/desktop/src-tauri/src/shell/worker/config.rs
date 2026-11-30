//! Applying saved shortcut preferences to the live Carbon set and the key tap,
//! and suspending them while the recorder listens.
use super::Worker;
use crate::shell::bindings::{
    blocking_failure, parse_cancel, parse_contextual, parse_dictation, parse_entry_bindings,
    parse_modes, reconcile_entry_status, register_optional, registration_failure,
    release_capture_bindings, restore_capture_bindings, should_change_login, switch_bindings,
    update_capture_status, TapSlots,
};
use crate::shell::platform::{key_matcher, read_login, set_login};
use jargon_vault::Preferences;
use tauri_plugin_global_shortcut::Shortcut;
impl Worker {
    /// Recorder suspension changes the live Carbon set, not the saved preferences.
    /// Every recovery path retries missing keys and reports the actual result.
    /// Only Carbon slots are handled here; the caller then removes or re-activates
    /// the key tap, whose status (and the fault overlay) is applied last.
    pub(super) fn capture_hotkeys(&mut self, recording: bool) {
        let mut live = [self.shortcut, self.contextual, self.modes[0], self.modes[1]];
        let names = ["Dictation", "Command", "Plain dictation", "Prompt"];
        let labels = [
            Some(self.prefs.dictation_shortcut.as_str()),
            self.prefs.contextual_shortcut.as_deref(),
            self.prefs.plain_shortcut.as_deref(),
            self.prefs.prompt_shortcut.as_deref(),
        ];
        let failures = if recording {
            let failures = release_capture_bindings(&mut live, &|_, key| {
                self.shell.unregister_entry(&self.entries, key)
            });
            // A failed login rollback can leave confirmed-live keys outside the
            // saved slots. Release those too, so they cannot swallow recorder input.
            let remaining = self.entries.borrow().live.clone();
            for key in remaining {
                let _ = self.shell.unregister_entry(&self.entries, key);
            }
            failures
        } else {
            let wanted = match parse_entry_bindings(&self.prefs) {
                Ok(wanted) => wanted,
                Err(error) => {
                    self.shell.status_mut().shortcut_error = Some(error);
                    return;
                }
            };
            restore_capture_bindings(&mut live, wanted, &|slot, key| {
                self.entries.borrow_mut().register(key, &|key| {
                    self.shell
                        .register(key)
                        .map_err(|_| registration_failure(Some(names[slot]), labels[slot]))
                })
            })
        };
        self.shortcut = live[0];
        self.contextual = live[1];
        self.modes = [live[2], live[3]];
        let mut status = self.shell.status_mut();
        update_capture_status(&mut status, &live, &failures);
        if let Some(error) = self.entries.borrow().fault_message() {
            status.shortcut_error = Some(error);
        }
    }
    pub(super) fn apply_config(
        &mut self,
        next: &Preferences,
        explicit: bool,
    ) -> Result<(), String> {
        if let Some(error) = self.entries.borrow().fault_message() {
            return Err(error);
        }
        let result = self.apply_config_inner(next, explicit);
        let entries = self.entries.borrow();
        let mut live = parse_entry_bindings(&self.prefs).unwrap_or([
            self.shortcut,
            self.contextual,
            self.modes[0],
            self.modes[1],
        ]);
        let mut status = self.shell.status_mut();
        // Carbon slots from confirmed ownership; the caller's activate_taps
        // then reports the tap slots and keeps any fault as the headline.
        reconcile_entry_status(
            &entries,
            &mut live,
            &mut status,
            result.as_ref().err().map(String::as_str),
        );
        self.shortcut = live[0];
        self.contextual = live[1];
        self.modes = [live[2], live[3]];
        if let Some(fault) = entries.fault_message() {
            status.shortcut_error = Some(fault.clone());
            return Err(match result {
                Err(error) if error != fault => format!("{error} {fault}"),
                _ => fault,
            });
        }
        result
    }
    fn apply_config_inner(&mut self, next: &Preferences, explicit: bool) -> Result<(), String> {
        let dictation = parse_dictation(next)?;
        let _ = parse_cancel(next)?;
        let context = parse_contextual(next)?;
        let mode_bindings = parse_modes(next)?;
        let key = dictation.carbon;
        let context_key = context.as_ref().and_then(|b| b.carbon);
        let mode_keys = [
            mode_bindings[0].as_ref().and_then(|b| b.carbon),
            mode_bindings[1].as_ref().and_then(|b| b.carbon),
        ];
        // Slots follow EntryTrigger: dictation, plain, prompt, command.
        let next_taps: TapSlots = [
            (Some(&dictation), Some(next.dictation_shortcut.as_str())),
            (mode_bindings[0].as_ref(), next.plain_shortcut.as_deref()),
            (mode_bindings[1].as_ref(), next.prompt_shortcut.as_deref()),
            (context.as_ref(), next.contextual_shortcut.as_deref()),
        ]
        .map(|(binding, accelerator)| {
            binding
                .filter(|b| b.carbon.is_none())
                .zip(accelerator)
                .map(|(b, a)| (b.combo.clone(), a.to_string()))
        });
        // Include confirmed-live rollback leftovers, even when no saved slot
        // dispatches them, so a successful configure releases every obsolete key.
        let old = self.entries.borrow().live.clone();
        let named: Vec<(u32, &str, &str)> = [
            (key, "Dictation", Some(next.dictation_shortcut.as_str())),
            (context_key, "Command", next.contextual_shortcut.as_deref()),
            (
                mode_keys[0],
                "Plain dictation",
                next.plain_shortcut.as_deref(),
            ),
            (mode_keys[1], "Prompt", next.prompt_shortcut.as_deref()),
        ]
        .into_iter()
        .filter_map(|(binding, name, keys)| Some((binding?.id(), name, keys?)))
        .collect();
        let register = |key: Shortcut| {
            self.entries.borrow_mut().register(key, &|key| {
                self.shell.register(key).map_err(|_| {
                    let entry = named.iter().find(|(id, _, _)| *id == key.id());
                    registration_failure(entry.map(|e| e.1), entry.map(|e| e.2))
                })
            })
        };
        let unregister = |key| self.shell.unregister_entry(&self.entries, key);
        // Command, Plain and Prompt are best-effort: one that macOS refuses is
        // dropped and reported on its own, so it can never block saving
        // unrelated settings or take dictation down with it. Only an explicit
        // edit that changes that very shortcut fails the transaction.
        let optional_changed = [
            self.prefs.contextual_shortcut != next.contextual_shortcut,
            self.prefs.plain_shortcut != next.plain_shortcut,
            self.prefs.prompt_shortcut != next.prompt_shortcut,
        ];
        let (optional, failures, pre_added) =
            register_optional([context_key, mode_keys[0], mode_keys[1]], &old, &register);
        if let Some(error) = blocking_failure(explicit, &optional_changed, &failures) {
            for added in &pre_added {
                let _ = unregister(*added);
            }
            return Err(error.clone());
        }
        let context_key = optional[0];
        let mode_keys = [optional[1], optional[2]];
        let new: Vec<_> = [key, context_key, mode_keys[0], mode_keys[1]]
            .into_iter()
            .flatten()
            .collect();
        // Keys registered above are already live; do not register them twice.
        let register_new = |key: Shortcut| {
            if pre_added.iter().any(|added| added.id() == key.id()) {
                Ok(())
            } else {
                register(key)
            }
        };
        if let Err(error) = switch_bindings(&old, &new, &register_new, &unregister) {
            for added in &pre_added {
                let _ = unregister(*added);
            }
            return Err(error);
        }
        let prior_login = read_login();
        let login = if should_change_login(
            explicit,
            self.prefs.open_at_login,
            next.open_at_login,
            prior_login,
        ) {
            set_login(next.open_at_login)
        } else {
            Ok(prior_login)
        };
        let login = match login {
            Ok(value) => value,
            Err(error) => {
                if let Err(rollback) = switch_bindings(&new, &old, &register, &unregister) {
                    let failure = format!("{error} Shortcut rollback also failed: {rollback}");
                    return Err(failure);
                }
                return Err(error);
            }
        };
        self.shortcut = key;
        self.contextual = context_key;
        self.modes = mode_keys;
        key_matcher().configure(
            next_taps
                .iter()
                .enumerate()
                .filter_map(|(slot, entry)| entry.as_ref().map(|(combo, _)| (slot, combo.clone())))
                .collect(),
        );
        self.taps = next_taps;
        self.prefs = next.clone();
        let mut status = self.shell.status_mut();
        status.shortcut = next.dictation_shortcut.clone();
        status.shortcut_registered = true;
        status.shortcut_error = None;
        status.plain_shortcut_registered = mode_keys[0].is_some();
        status.prompt_shortcut_registered = mode_keys[1].is_some();
        status.mode_shortcut_error = None;
        status.contextual_shortcut_registered = context_key.is_some();
        status.contextual_shortcut_error = None;
        for (slot, error) in &failures {
            let field = if *slot == 0 {
                &mut status.contextual_shortcut_error
            } else {
                &mut status.mode_shortcut_error
            };
            *field = Some(match field.take() {
                Some(prior) => format!("{prior} {error}"),
                None => error.clone(),
            });
        }
        status.login_status = login;
        Ok(())
    }
}
