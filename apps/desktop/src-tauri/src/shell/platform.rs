//! The C callbacks the native shell calls back into, and the shell's platform
//! calls (through `jargon_domain::native`) with their non-macOS fallbacks.
use super::{Command, LoginItemStatus, ShellAction, NATIVE_SHELL};
use crate::keys;
use crate::keytap;
use crate::pill::Pill;
use std::{
    sync::{atomic::Ordering, Mutex, OnceLock},
    time::Instant,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::Code;
/// Matcher for the shortcuts the native key tap watches. The tap thread calls
/// it synchronously for every key event; the worker only configures and resets
/// it, so the lock is never held for long.
pub(super) fn key_matcher() -> std::sync::MutexGuard<'static, keytap::Matcher> {
    pub(super) static MATCHER: OnceLock<Mutex<keytap::Matcher>> = OnceLock::new();
    MATCHER
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}
/// Called by the native tap for every key event (0 flags changed, 1 down,
/// 2 up, 3 the tap was re-enabled after macOS paused it). Returns the verdict.
#[cfg(target_os = "macos")]
pub(super) extern "C" fn native_key(kind: i32, code: u16, flags: u64, repeat: bool) -> i32 {
    let now = Instant::now();
    let outcome = {
        let mut matcher = key_matcher();
        match kind {
            0 => matcher.flags(code, flags, now),
            1 => matcher.key_down(code, flags, repeat, now),
            2 => matcher.key_up(code, flags, now),
            // macOS paused the tap, so events were missed: end every held
            // shortcut (a hold-to-talk must not stay latched), then start over.
            _ => keytap::Outcome {
                verdict: keytap::Verdict::Pass,
                edges: matcher.release_all(),
                replay: vec![],
            },
        }
    };
    if let Some(shell) = NATIVE_SHELL.get() {
        for (slot, edge) in outcome.edges.iter().copied() {
            let _ = shell.shared.tx.send(Command::Key(slot, edge));
        }
    }
    outcome.code()
}
/// The native timer for a held first key fired: it was typed, not a chord.
#[cfg(target_os = "macos")]
pub(super) extern "C" fn native_key_expire() {
    key_matcher().expire(Instant::now());
}
/// While the recorder listens: fn/Globe and Caps Lock, which the WebView does
/// not report as held keys.
#[cfg(target_os = "macos")]
pub(super) extern "C" fn native_capture_key(code: u16, down: bool) {
    if let Some(shell) = NATIVE_SHELL.get() {
        let code = if code == 63 { "Fn" } else { "CapsLock" };
        let _ = shell.shared.app.emit(
            "shortcut-capture-key-v1",
            serde_json::json!({ "code": code, "down": down }),
        );
    }
}
pub(super) fn accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        jargon_domain::native::accessibility_trusted()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
pub(super) fn physical_key_down(code: u16) -> bool {
    #[cfg(target_os = "macos")]
    {
        jargon_domain::native::key_is_down(code)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = code;
        false
    }
}
/// Current-layout keycaps of the printable keys, read on the main thread.
pub(super) fn read_key_labels() -> Vec<(u16, String)> {
    #[cfg(target_os = "macos")]
    {
        keys::KEYS
            .iter()
            .filter(|key| key.printable)
            .filter_map(|key| {
                let label = jargon_domain::native::key_label(key.code)?;
                let label = label.trim().to_uppercase();
                (!label.is_empty() && label.chars().all(|c| !c.is_control()))
                    .then_some((key.code, label))
            })
            .collect()
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![]
    }
}
pub(super) extern "C" fn native_event(event: i32) {
    if let Some(shell) = NATIVE_SHELL.get() {
        // Sleep, an inactive session and a lock suspend the shell and purge; a screen
        // change only purges.
        if let Some(cause) = crate::privacy_diagnostics::PurgeCause::shell(event) {
            if cause != crate::privacy_diagnostics::PurgeCause::ShellScreenParameters {
                shell.shared.suspended.store(true, Ordering::Release);
            }
            shell.hide_and_reset();
            (shell.shared.callbacks.on_action)(ShellAction::PrivacyPurge(cause));
            return;
        }
        match event {
            2 => {
                shell.shared.suspended.store(false, Ordering::Release);
                let _ = shell.shared.tx.send(Command::Resume);
                // A sleep or lock unloaded the speech model; load it again now, off the
                // main thread, so the first press afterwards does not wait on a cold load.
                if let Some(runtime) = shell.shared.app.try_state::<crate::runtime::Runtime>() {
                    runtime.warm_speech();
                }
            }
            4 => {
                let _ = shell.shared.tx.send(Command::Menu("shell-stop".into()));
            }
            5 => {
                let _ = shell.shared.tx.send(Command::Menu("shell-cancel".into()));
            }
            6 => {
                let _ = shell.shared.tx.send(Command::Menu("shell-settings".into()));
            }
            _ => {}
        }
    }
}
pub(super) fn login_status(code: i32) -> LoginItemStatus {
    match code {
        0 => LoginItemStatus::NotRegistered,
        1 => LoginItemStatus::Enabled,
        2 => LoginItemStatus::RequiresApproval,
        _ => LoginItemStatus::Unavailable,
    }
}
pub(super) fn read_login() -> LoginItemStatus {
    #[cfg(target_os = "macos")]
    {
        login_status(jargon_domain::native::login_status())
    }
    #[cfg(not(target_os = "macos"))]
    {
        LoginItemStatus::Unavailable
    }
}
pub(super) fn set_login(enabled: bool) -> Result<LoginItemStatus, String> {
    #[cfg(target_os = "macos")]
    {
        let code = jargon_domain::native::set_login(enabled);
        if code < 0 {
            Err("macOS could not update Open at Login. Check System Settings → General → Login Items.".into())
        } else {
            Ok(login_status(code))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = enabled;
        Err("Open at Login is unavailable on this platform.".into())
    }
}
pub(super) fn build_panel(_app: &AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let logo = include_bytes!(concat!(env!("OUT_DIR"), "/tray.rgba"));
        if jargon_domain::native::create_panel(logo) {
            Ok(())
        } else {
            Err("The native recording panel could not create its controls.".into())
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("The non-activating recording panel requires macOS.".into())
    }
}
/// Draws the pill. Hidden always applies; anything visible is dropped while
/// suspended or when a privacy reset happened after this render was queued.
pub(super) fn render_pill(app: &AppHandle, pill: &Pill) {
    let (kind, text) = pill.native();
    let mode = pill.mode().code();
    let text = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
    let epoch = NATIVE_SHELL
        .get()
        .map(|shell| shell.shared.panel_epoch.load(Ordering::Acquire));
    let _ = app.run_on_main_thread(move || {
        if kind != 0
            && NATIVE_SHELL.get().is_some_and(|shell| {
                shell.shared.suspended.load(Ordering::Acquire)
                    || Some(shell.shared.panel_epoch.load(Ordering::Acquire)) != epoch
            })
        {
            return;
        }
        #[cfg(target_os = "macos")]
        jargon_domain::native::render_pill(kind, mode, &text);
        #[cfg(not(target_os = "macos"))]
        let _ = (kind, mode, text);
    });
}
pub(super) fn panel_visibility(app: &AppHandle, visible: bool) {
    let epoch = NATIVE_SHELL
        .get()
        .map(|shell| shell.shared.panel_epoch.load(Ordering::Acquire));
    let _ = app.run_on_main_thread(move || {
        if visible
            && NATIVE_SHELL.get().is_some_and(|shell| {
                shell.shared.suspended.load(Ordering::Acquire)
                    || Some(shell.shared.panel_epoch.load(Ordering::Acquire)) != epoch
            })
        {
            return;
        }
        #[cfg(target_os = "macos")]
        jargon_domain::native::set_panel_visible(visible);
    });
}
pub(super) fn key_code(code: Code) -> Option<u16> {
    keys::KEYS
        .iter()
        .find(|key| key.carbon == Some(code))
        .map(|key| key.code)
}
pub(super) fn physical_down(code: Code) -> bool {
    #[cfg(target_os = "macos")]
    {
        key_code(code).is_some_and(jargon_domain::native::key_is_down)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = code;
        true
    }
}
