// Bootstrap lineage: Handy ba10ce1, MIT. Session authority and privacy wiring are Jargon-owned.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app_setup;
mod capabilities;
mod chatgpt;
mod chord;
mod dry_run;
mod dry_run_ipc;
mod external;
mod history;
mod in_app;
mod keys;
mod keytap;
mod library;
mod local_cli;
mod pill;
mod portability;
mod privacy_diagnostics;
mod runtime;
mod settings;
mod shell;
mod shortcut_label;
mod update_recovery_driver;
mod update_recovery_host;
use jargon_domain::{ApiError, ApiResponseV1, Coordinator, ErrorCode, EventKind, LifecycleEventV1};
use privacy_diagnostics::{PurgeCause, PurgeTrace};
use std::{
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tauri::{Emitter, Manager};
pub(crate) static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static EXTERNAL_DEBOUNCE: Mutex<external::Debounce> = Mutex::new(external::Debounce::new());
/// jargon://dictation/<verb> from another app. The verb joins the shell queue the
/// menu and hotkeys use. A URL that arrives before the shell exists (the app was
/// just launched by it) is dropped rather than queued: nothing records until the
/// shell, permissions and settings are up, and the caller can simply ask again.
fn handle_external<'a>(app: &tauri::AppHandle, urls: impl IntoIterator<Item = &'a str>) {
    let Some(shell) = app.try_state::<shell::Shell>() else {
        return;
    };
    for url in urls {
        let enabled = || {
            app.try_state::<settings::SettingsState>()
                .and_then(|settings| settings.snapshot().ok())
                .is_some_and(|settings| settings.preferences.external_trigger)
        };
        let Ok(mut debounce) = EXTERNAL_DEBOUNCE.lock() else {
            return;
        };
        let admitted = external::admit(url, enabled, &mut debounce, std::time::Instant::now());
        drop(debounce);
        if let Some(verb) = admitted {
            shell.external(verb);
        }
    }
}
struct NativeState(Mutex<Coordinator>);
fn publish(app: &tauri::AppHandle, event: LifecycleEventV1) {
    // No content logging. A lost event is repaired by GetSessionSnapshot.
    let _ = app.emit_to("main", "practice-lifecycle-v1", event);
}
fn purge(app: &tauri::AppHandle, cause: PurgeCause) {
    let trace = PurgeTrace::begin(cause);
    if let Some(update) = app.try_state::<update_recovery_host::UpdateState>() {
        if let Ok(Some(admitted)) = update.0.cancel_preparation() {
            let controller = update.0.clone();
            std::thread::spawn(move || {
                let _ = controller.execute(admitted);
            });
        }
    }
    if let Some(shell) = app.try_state::<shell::Shell>() {
        shell.hide_and_reset();
    }
    if let Some(state) = app.try_state::<runtime::Runtime>() {
        // Only a display change keeps the device in use; sleep, lock, quit and exit do not.
        state.purge(app, cause == PurgeCause::ShellScreenParameters);
    }
    if let Some(history) = app.try_state::<history::HistoryState>() {
        let _ = history.suspend();
    }
    if let Some(registry) = app.try_state::<capabilities::CapabilityState>() {
        registry.purge();
    }
    if let Some(store) = app.try_state::<portability::PortabilityState>() {
        store.purge();
    }
    let _ = app.emit("privacy-purged-v1", ());
    let generations = if let Ok(mut coordinator) = app.state::<NativeState>().0.lock() {
        let before = coordinator.snapshot().generation;
        let outcome = coordinator.purge(EventKind::PrivacyPurged);
        let emitted = outcome.event.is_some();
        if let Some(event) = outcome.event {
            publish(app, event);
        }
        Some((before, coordinator.snapshot().generation, emitted))
    } else {
        None
    };
    trace.finish(generations);
}
extern "C" fn native_privacy_purge(cause: i32) {
    if let Some(app) = APP.get() {
        purge(app, PurgeCause::direct(cause));
    }
}
#[tauri::command]
fn practice_ipc(
    app: tauri::AppHandle,
    state: tauri::State<NativeState>,
    payload: String,
) -> ApiResponseV1 {
    let Ok(mut coordinator) = state.0.lock() else {
        return ApiResponseV1::Rejected {
            error: ApiError::new(ErrorCode::AuthorityUnavailable),
        };
    };
    if let Some(event) = coordinator.expire() {
        publish(&app, event);
    }
    match coordinator.dispatch_json(&payload) {
        Ok(outcome) => {
            if let Some(event) = outcome.event {
                publish(&app, event);
            }
            if let Some(ticket) = outcome.pending {
                let app = app.clone();
                std::thread::spawn(move || {
                    // Deliberate synthetic work interval, not simulated ASR/provider progress.
                    std::thread::sleep(Duration::from_millis(700));
                    if let Ok(mut coordinator) = app.state::<NativeState>().0.lock() {
                        if let Some(event) = coordinator.complete(ticket) {
                            publish(&app, event);
                        }
                    }
                });
            }
            ApiResponseV1::Accepted {
                snapshot: outcome.snapshot,
            }
        }
        Err(error) => ApiResponseV1::Rejected { error },
    }
}
#[tauri::command]
fn shell_status(app: tauri::AppHandle) -> Result<shell::ShellStatus, String> {
    app.try_state::<shell::Shell>()
        .map(|shell| {
            // The keyboard layout may have changed; the labels follow it.
            shell.refresh_key_labels();
            shell.status()
        })
        .ok_or_else(|| "Menu controls are still starting.".into())
}
#[tauri::command]
fn shortcut_capture(app: tauri::AppHandle, active: bool) -> Result<(), String> {
    app.try_state::<shell::Shell>()
        .map(|shell| shell.set_capture(active))
        .ok_or_else(|| "Menu controls are still starting.".into())
}
fn main() {
    if jargon_bundled_rewrite::is_worker_invocation() {
        if jargon_bundled_rewrite::run_worker().is_err() {
            std::process::exit(1);
        }
        return;
    }
    if jargon_speech::is_worker_invocation() {
        if jargon_speech::run_worker().is_err() {
            std::process::exit(1);
        }
        return;
    }
    let background = std::env::args().any(|arg| arg == "--background");
    let mut application = match app_setup::build() {
        Ok(application) => application,
        Err(error) => {
            eprintln!("Jargon native runtime could not start: {error}");
            std::process::exit(1);
        }
    };
    #[cfg(target_os = "macos")]
    application.set_activation_policy(if background {
        tauri::ActivationPolicy::Prohibited
    } else {
        tauri::ActivationPolicy::Accessory
    });
    application.run(move |app, event| app_setup::on_run_event(app, event, background));
}
