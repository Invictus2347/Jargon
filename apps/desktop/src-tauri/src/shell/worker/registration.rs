//! The worker's side of the shell: Carbon registration, the key tap, the
//! recorder's key monitor and the panel's context label.
#[cfg(target_os = "macos")]
use crate::keytap;
use crate::shell::bindings::{apply_tap_status, EntryRegistrations, TapSlots};
use crate::shell::platform::accessibility_trusted;
#[cfg(target_os = "macos")]
use crate::shell::platform::{native_capture_key, native_key, native_key_expire};
use crate::shell::{Command, Shell};
#[cfg(target_os = "macos")]
use jargon_domain::native;
use std::sync::atomic::Ordering;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};

impl Shell {
    /// Install or remove the native key tap. Returns whether it is live.
    pub(super) fn key_tap(&self, on: bool) -> bool {
        let live = &self.shared.tap_live;
        if on && live.load(Ordering::Acquire) {
            return true;
        }
        #[cfg(target_os = "macos")]
        let installed = if on {
            native::keytap_install(
                native_key,
                native_key_expire,
                keytap::PAIR_WINDOW.as_millis() as u32,
            )
        } else {
            native::keytap_remove();
            false
        };
        #[cfg(not(target_os = "macos"))]
        let installed = false;
        let installed = on && installed;
        live.store(installed, Ordering::Release);
        installed
    }
    /// fn/Globe and Caps Lock reports for the recorder (a no-op off macOS).
    pub(super) fn capture_monitor(&self, on: bool) {
        #[cfg(target_os = "macos")]
        native::capture_monitor(on, native_capture_key);
        #[cfg(not(target_os = "macos"))]
        let _ = on;
    }
    /// Install the key tap for the shortcuts Carbon cannot express and report
    /// each one as active, or not active with the reason. Returns true while
    /// one is waiting for Accessibility (or a tap macOS refused), so the
    /// worker retries and the shortcut comes to life once it is allowed.
    pub(super) fn activate_taps(
        &self,
        taps: &TapSlots,
        entries: &std::cell::RefCell<EntryRegistrations>,
    ) -> bool {
        let wanted = taps.iter().any(Option::is_some);
        let trusted = accessibility_trusted();
        let live = wanted && trusted && self.key_tap(true);
        if !live {
            // Not wanted, or Accessibility is gone: no tap stays installed.
            self.key_tap(false);
        }
        let mut status = self.shared.status.lock().unwrap_or_else(|e| e.into_inner());
        apply_tap_status(
            &mut status,
            taps,
            live,
            trusted,
            entries.borrow().fault_message(),
        );
        wanted && !live
    }
    pub(super) fn register(&self, shortcut: Shortcut) -> Result<(), String> {
        let tx = self.shared.tx.clone();
        self.shared
            .app
            .global_shortcut()
            .on_shortcut(shortcut, move |_, key, event| {
                let _ = tx.send(Command::Hotkey(key.id(), event.state()));
            })
            .map_err(|_| {
                "This shortcut could not be registered. Choose another combination; the menu remains available."
                    .into()
            })
    }
    pub(super) fn unregister_entry(
        &self,
        entries: &std::cell::RefCell<EntryRegistrations>,
        key: Shortcut,
    ) -> Result<(), String> {
        entries.borrow_mut().unregister(key, &|key| {
            self.shared
                .app
                .global_shortcut()
                .unregister(key)
                .map_err(|_| {
                    format!(
                        "Shortcut ({}) could not be released.",
                        crate::shortcut_label::display(&key.to_string())
                    )
                })
        })
    }
    pub(super) fn render_context_label(&self, label: Option<String>, epoch: u64) {
        let clearing = label.is_none();
        let shared = self.shared.clone();
        let label =
            std::ffi::CString::new(label.unwrap_or_default().replace('\0', "")).unwrap_or_default();
        let _ = self.shared.app.run_on_main_thread(move || {
            if shared.panel_epoch.load(Ordering::Acquire) != epoch
                || (!clearing && shared.suspended.load(Ordering::Acquire))
            {
                return;
            }
            #[cfg(target_os = "macos")]
            native::set_context_label(&label);
        });
    }
}
