//! Builds the Tauri application: plugins, IPC handlers, store startup in the
//! order update recovery requires, the menu-bar shell and its action queue.
use crate::privacy_diagnostics::PurgeCause;
use crate::{
    capabilities, chatgpt, dry_run_ipc, external, handle_external, history, in_app, library,
    local_cli, portability, publish, purge, runtime, settings, shell, update_recovery_host,
    NativeState, APP,
};
use jargon_domain::dictation::DictationCommand;
use jargon_domain::session_entry::HeldSession;
use jargon_domain::update_recovery::{native_app_data, new_directory, StoreProcessLease};
use jargon_domain::Coordinator;
use std::{
    error::Error,
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};
use tauri::{App, AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_deep_link::DeepLinkExt;

pub fn build() -> tauri::Result<tauri::App> {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // A jargon:// URL handed to a second process is a trigger, not a request
            // to show the window (macOS normally delivers URLs to this process instead).
            let urls: Vec<&str> = args
                .iter()
                .map(String::as_str)
                .filter(|arg| external::is_url_argument(arg))
                .collect();
            if !urls.is_empty() {
                handle_external(app, urls);
            } else if !args.iter().any(|arg| arg == "--background") {
                shell::open_settings_on_main_thread(app);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(NativeState(Mutex::new(Coordinator::new())))
        .manage(portability::PortabilityState::default())
        .manage(capabilities::CapabilityState::default())
        .invoke_handler(tauri::generate_handler![
            crate::practice_ipc,
            dry_run_ipc::dry_run_available,
            dry_run_ipc::dry_run_compile,
            runtime::dictation_ipc,
            runtime::input_devices,
            runtime::speech_ipc,
            runtime::setup::setup_permission_status,
            runtime::setup::setup_request_permission,
            runtime::setup::setup_relaunch,
            settings::settings_ipc,
            library::library_ipc,
            runtime::phrases::phrase_ipc,
            runtime::insertion::insertion_ipc,
            runtime::composition::composition_ipc,
            runtime::direct::direct_ipc,
            runtime::anthropic::anthropic_ipc,
            runtime::router::router_ipc,
            chatgpt::chatgpt_ipc,
            local_cli::local_cli_ipc,
            runtime::diagnostics::diagnostics_ipc,
            runtime::reply::reply_ipc,
            runtime::screenshot::screenshot_ipc,
            runtime::ocr::ocr_ipc,
            runtime::invocation::invocation_ipc,
            update_recovery_host::update_recovery_ipc,
            runtime::model_availability::model_availability_ipc,
            runtime::preparation::preparation_ipc,
            runtime::window_context::window_ipc,
            runtime::history::history_ipc,
            runtime::bundled::bundled_ipc,
            runtime::meaning::meaning_ipc,
            runtime::recognition::recognition_ipc,
            runtime::selection::selection_ipc,
            runtime::profiles::profile_ipc,
            capabilities::capability_registry_ipc,
            portability::portability_ipc,
            crate::shell_status,
            crate::shortcut_capture,
            in_app::dictation_insert_result
        ])
        .setup(setup)
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                purge(window.app_handle(), PurgeCause::WindowCloseRequested);
            }
        })
        .build(tauri::generate_context!())
}

fn setup(app: &mut App) -> Result<(), Box<dyn Error>> {
    let handle = app.handle().clone();
    // Deliberately not get_current(): the URL that cold-launched the app is dropped.
    let url_handle = handle.clone();
    app.deep_link().on_open_url(move |event| {
        let urls = event.urls();
        handle_external(&url_handle, urls.iter().map(|url| url.as_str()));
    });
    let data = app.path().app_data_dir()?;
    local_cli::init(&data.join("local-cli"));
    let chatgpt = Arc::new(chatgpt::ChatgptState::default());
    let runtime = runtime::Runtime::new(data.join("speech"), chatgpt.clone())?;
    app.manage(runtime.clone());
    app.manage(chatgpt);
    runtime.monitor(handle.clone());
    runtime.observe_meaning(&handle);
    runtime.warm_speech();
    let settings = settings::SettingsState::new(data.join("vault").join("personal.db"));
    app.manage(settings.clone());
    app.manage(history::HistoryState::new(
        data.join("vault").join("history.sqlcipher"),
        "9f00af83-4419-461e-8e62-ce09d1cdbf49".into(),
        "com.jargon.desktop.vault".into(),
    ));
    // Retain store-process ownership before opening either encrypted store.
    let store_process = Arc::new(claim_native_store(&data)?);
    app.manage(store_process.clone());
    let updater = update_recovery(&handle, data.clone(), store_process)?;
    let startup = updater.startup_probe().map_err(io::Error::other)?;
    if startup.block_store_open {
        settings
            .begin_update_maintenance()
            .map_err(io::Error::other)?
            .close();
        app.state::<history::HistoryState>()
            .begin_update_maintenance()
            .map_err(io::Error::other)?
            .close();
    }
    app.manage(updater);
    app.manage(runtime::diagnostics::DiagnosticsState(Mutex::new(
        jargon_domain::diagnostics::DiagnosticsStore::open(
            data.join("diagnostics").join("events.json"),
            runtime::diagnostics::now(),
        ),
    )));
    let stores_handle = handle.clone();
    std::thread::spawn(move || open_stores(stores_handle, settings, startup));
    let _ = APP.set(handle.clone());
    #[cfg(target_os = "macos")]
    jargon_domain::native::install_privacy_observers(crate::native_privacy_purge);
    std::thread::spawn(move || expire_every_second(handle));
    Ok(())
}

/// The app data directory must be the native one, a real directory and private to
/// this user; the returned lease marks this process as the one using its stores.
fn claim_native_store(data: &Path) -> io::Result<StoreProcessLease> {
    if data != native_app_data().map_err(io::Error::other)? {
        return Err(io::Error::other("Unexpected native store location."));
    }
    std::fs::create_dir_all(data)?;
    if std::fs::symlink_metadata(data)?.file_type().is_symlink() {
        return Err(io::Error::other("Unsafe native store location."));
    }
    std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700))?;
    let update_root = data.join("updates");
    if !update_root.exists() {
        new_directory(&update_root).map_err(io::Error::other)?;
    }
    StoreProcessLease::acquire_root(&update_root).map_err(io::Error::other)
}

/// The update recovery controller. Only the signed app in an Applications folder
/// may resume an update; a failure there, or an update in flight without that
/// app, keeps the stores closed rather than opening fresh ones.
fn update_recovery(
    handle: &AppHandle,
    data: PathBuf,
    store_process: Arc<StoreProcessLease>,
) -> io::Result<update_recovery_host::UpdateState> {
    let has_active = match std::fs::symlink_metadata(data.join("updates/active.json")) {
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    let executable = std::env::current_exe()?;
    let bundle = executable
        .ancestors()
        .find(|p| p.extension().is_some_and(|v| v == "app"));
    let user_install = native_app_data().ok().and_then(|p| {
        p.ancestors()
            .nth(3)
            .map(|home| home.join("Applications/Jargon.app"))
    });
    let installed = bundle.is_some_and(|p| {
        p == Path::new("/Applications/Jargon.app") || user_install.as_deref() == Some(p)
    });
    match bundle {
        Some(bundle) => match update_recovery_host::UpdateState::new(
            handle.clone(),
            data,
            bundle.to_path_buf(),
            store_process,
        ) {
            Ok(value) => Ok(value),
            Err(error) if has_active || installed => Err(io::Error::other(format!(
                "Update recovery must finish before stores can open: {error}"
            ))),
            Err(_) => Ok(update_recovery_host::UpdateState::default()),
        },
        None if has_active => Err(io::Error::other(
            "An active update requires the signed installed app or recovery helper; stores remain closed.",
        )),
        None => Ok(update_recovery_host::UpdateState::default()),
    }
}

/// Opens the stores, restores saved routes, installs the shell, then keeps the
/// stores maintained for the life of the app. Runs on its own thread.
fn open_stores(
    handle: AppHandle,
    settings: settings::SettingsState,
    startup: update_recovery_host::StartupUpdate,
) {
    let opened_ok = !startup.block_store_open && restore_saved_state(&handle, &settings);
    if let Ok(snapshot) = settings.snapshot() {
        let prefs = snapshot.preferences.clone();
        // The saved term-matching model loads on its own thread from here.
        handle
            .state::<runtime::Runtime>()
            .sync_meaning(prefs.meaning_model_id.as_deref());
        let _ = handle.emit("settings-changed-v1", snapshot);
        let shell_handle = handle.clone();
        let _ = handle.run_on_main_thread(move || {
            if let Err(message) = install_shell(&shell_handle, &prefs) {
                shell_handle
                    .state::<runtime::Runtime>()
                    .report_error(&shell_handle, &message);
            }
        });
    }
    // History maintenance opens the encrypted history store (Keychain,
    // possibly a prompt) and can take a while. It runs only after the
    // hotkeys and menu are installed, so the first press never waits on it.
    if !startup.block_store_open {
        let _ = handle.state::<runtime::Runtime>().maintain_history(&handle);
        if startup.health_required && opened_ok {
            if let Err(message) = handle
                .state::<update_recovery_host::UpdateState>()
                .startup_health()
            {
                handle
                    .state::<runtime::Runtime>()
                    .report_error(&handle, &message);
            }
        }
    }
    loop {
        std::thread::sleep(Duration::from_secs(60));
        maintain_stores(&handle, &settings);
    }
}

/// Opens the settings store and brings back the routes chosen in the last run.
/// Returns whether the store opened.
fn restore_saved_state(handle: &AppHandle, settings: &settings::SettingsState) -> bool {
    let opened = settings.open().is_ok();
    let runtime = handle.state::<runtime::Runtime>();
    let _ = runtime.initialize_direct(settings);
    let _ = runtime.initialize_router(settings);
    // Anthropic and ChatGPT routes chosen in the last run come back too, with
    // saved keys and sign-ins found by presence alone (no Keychain prompt).
    let _ = runtime.initialize_anthropic(settings);
    runtime.restore_chatgpt_route(handle);
    opened
}

fn maintain_stores(handle: &AppHandle, settings: &settings::SettingsState) {
    if handle
        .state::<update_recovery_host::UpdateState>()
        .startup_probe()
        .map_or(true, |state| state.block_store_open)
    {
        return;
    }
    settings.maintain();
    if let Ok(mut store) = handle
        .state::<runtime::diagnostics::DiagnosticsState>()
        .0
        .lock()
    {
        let _ = store.snapshot(runtime::diagnostics::now());
    }
    if let Err(message) = handle.state::<runtime::Runtime>().maintain_history(handle) {
        let _ = handle.emit("history-error-v1", message);
    }
}

fn expire_every_second(handle: AppHandle) {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        handle.state::<portability::PortabilityState>().expire();
        if let Ok(mut coordinator) = handle.state::<NativeState>().0.lock() {
            if let Some(event) = coordinator.expire() {
                publish(&handle, event);
            }
        }
    }
}

/// A background (login-item) launch stays quiet; any other reopen shows the window,
/// visible or not, so the app comes to the front.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn should_show_on_reopen(background: bool) -> bool {
    !background
}

pub fn on_run_event(app: &AppHandle, event: RunEvent, background: bool) {
    match event {
        RunEvent::Ready => {
            app.state::<runtime::Runtime>().publish_bundled(app);
            #[cfg(target_os = "macos")]
            if background {
                let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            }
            if !background {
                let _ = shell::open_settings(app.clone());
            }
        }
        // Finder, Spotlight, Launchpad and `open` on a running menu-bar app land here.
        // The window was only hidden on close, so bring it back through the tray's path.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if should_show_on_reopen(background) {
                shell::open_settings_on_main_thread(app);
            }
        }
        RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none() {
                api.prevent_exit();
            } else {
                purge(app, PurgeCause::ExitRequested);
            }
        }
        RunEvent::Exit => {
            local_cli::warm_stop();
            purge(app, PurgeCause::Exit);
            if let Some(history) = app.try_state::<history::HistoryState>() {
                let _ = history.close();
            }
            if let Some(shell) = app.try_state::<shell::Shell>() {
                shell.shutdown();
            }
        }
        _ => {}
    }
}

fn install_shell(app: &AppHandle, prefs: &jargon_vault::Preferences) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let shell = shell::Shell::install(
        app,
        prefs,
        shell::ShellCallbacks {
            on_action: Arc::new(move |action| {
                let _ = tx.send(action);
            }),
        },
    )?;
    shell.set_jargon_available(false);
    app.manage(shell);
    // The routes were restored before the menu existed, so nothing has told it yet whether
    // Prompt and Command can rewrite. Off the main thread: a sign-in is read to answer.
    let routes = app.clone();
    std::thread::spawn(move || routes.state::<runtime::Runtime>().publish_bundled(&routes));
    // Right-click > Services > Auto Prompt with Jargon. Needs the pill, so after it.
    runtime::auto_prompt::install(app);
    let app = app.clone();
    // One queue establishes session identity before a quick Hold release.
    // The shell callback itself never blocks or reenters its configure worker.
    std::thread::spawn(move || {
        let mut held = HeldSession::default();
        for action in rx {
            if let Err(message) = dispatch(&app, &mut held, action) {
                app.state::<runtime::Runtime>().report_error(&app, &message);
                shell::open_settings_on_main_thread(&app);
            }
        }
    });
    Ok(())
}

fn dispatch(
    app: &AppHandle,
    held: &mut HeldSession,
    action: shell::ShellAction,
) -> Result<(), String> {
    use shell::ShellAction;
    let runtime = app.state::<runtime::Runtime>();
    match action {
        ShellAction::ContextualStart => start_contextual(app, held, None),
        ShellAction::HeldContextualStart(cycle) => start_contextual(app, held, Some(cycle)),
        ShellAction::Start => start(app, held, None, None)?,
        ShellAction::ModeStart(entry) => start(app, held, Some(entry), None)?,
        ShellAction::HeldStart { entry, cycle } => start(app, held, entry, Some(cycle))?,
        ShellAction::Stop => end(app, None, true)?,
        ShellAction::Cancel => end(app, None, false)?,
        ShellAction::HeldStop(cycle) => end(app, Some((&*held, cycle)), true)?,
        ShellAction::ChooseDestination => runtime.choose_output_target(app)?,
        ShellAction::IncludeWindow | ShellAction::RefreshWindow => {
            if let Some(key) = runtime.snapshot()?.session {
                runtime.capture_window(app, key, matches!(action, ShellAction::RefreshWindow))?;
            }
        }
        ShellAction::Ocr => {
            let result = runtime.capture_ocr(app);
            if let Some(key) = runtime.snapshot()?.session {
                runtime.publish_ocr(app, &key);
            }
            result?;
        }
        ShellAction::Screenshot => runtime.capture_screenshot(app)?,
        ShellAction::ReplySelection => runtime.capture_selected_reply(app)?,
        ShellAction::IncludeSelection => {
            let key = runtime
                .snapshot()?
                .session
                .ok_or("Create a draft before including selected text.")?;
            runtime.capture_selection(app, key)?;
        }
        ShellAction::PrivacyPurge(cause) => purge(app, cause),
        ShellAction::Quit => {
            purge(app, PurgeCause::TrayQuit);
            app.state::<shell::Shell>().shutdown();
            app.exit(0);
        }
    }
    Ok(())
}

/// A held press binds its cycle to the session it starts, so only its own
/// release can end it. A missing Command gate keeps its code: the window shows its fix.
fn start_contextual(app: &AppHandle, held: &mut HeldSession, cycle: Option<u64>) {
    // A failed Start never leaves an old hold bound to a new session.
    if cycle.is_some() {
        held.clear();
    }
    let runtime = app.state::<runtime::Runtime>();
    match runtime.start_contextual(app) {
        Ok(snapshot) => {
            if let Some(cycle) = cycle {
                held.bind(cycle, snapshot.session);
            }
        }
        Err(failure) => {
            runtime.report_fault(app, failure);
            shell::open_settings_on_main_thread(app);
        }
    }
}

fn start(
    app: &AppHandle,
    held: &mut HeldSession,
    entry: Option<jargon_domain::session_entry::ModeEntry>,
    cycle: Option<u64>,
) -> Result<(), String> {
    // A failed Start never leaves an old hold bound to a new session.
    if cycle.is_some() {
        held.clear();
    }
    let runtime = app.state::<runtime::Runtime>();
    let snapshot = if let Some(entry) = entry {
        runtime.start_mode(app, entry).map_err(|e| e.message)?
    } else {
        let prefs = app
            .state::<settings::SettingsState>()
            .snapshot()?
            .preferences;
        runtime
            .dispatch(
                app,
                DictationCommand::Start {
                    device_id: prefs.input_device_id,
                    literal: false,
                },
            )
            .map_err(|e| e.message)?
    };
    if let Some(cycle) = cycle {
        held.bind(cycle, snapshot.session);
    }
    Ok(())
}

/// Stops (keeping the audio) or cancels the current session. A held release
/// ends only the session its own press started.
fn end(app: &AppHandle, hold: Option<(&HeldSession, u64)>, keep: bool) -> Result<(), String> {
    let runtime = app.state::<runtime::Runtime>();
    let Some(session) = runtime.snapshot()?.session else {
        return Ok(());
    };
    if hold.is_some_and(|(held, cycle)| !held.owns(cycle, &session)) {
        return Ok(());
    }
    let command = if keep {
        DictationCommand::Stop { session }
    } else {
        DictationCommand::Cancel { session }
    };
    runtime.dispatch(app, command).map_err(|e| e.message)?;
    Ok(())
}

#[cfg(test)]
mod reopen_tests {
    use super::should_show_on_reopen;

    #[test]
    fn reopen_shows_the_window_unless_started_in_background() {
        assert!(should_show_on_reopen(false));
        assert!(!should_show_on_reopen(true));
    }
}
