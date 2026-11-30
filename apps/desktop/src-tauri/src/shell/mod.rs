//! Native tray, global-key reducer and non-activating recording panel. Device,
//! generation and persistence authority stay in the root runtime/settings owner.
use crate::chord;
use crate::keys;
use crate::pill::PillMode;
use jargon_domain::dictation::{CaptureMeter, DictationKey, DictationPhase, DictationSnapshot};
use jargon_vault::Preferences;
use schemars::JsonSchema;
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard, OnceLock,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::ShortcutState;
use ts_rs::TS;

mod bindings;
mod menu;
mod platform;
mod reducer;
mod worker;

#[cfg(target_os = "macos")]
use jargon_domain::native;
use menu::MenuItems;
use platform::{build_panel, native_event, panel_visibility, read_key_labels, read_login};
use worker::Worker;

#[derive(Debug, Clone)]
pub enum ShellAction {
    Start,
    ContextualStart,
    ModeStart(jargon_domain::session_entry::ModeEntry),
    HeldStart {
        cycle: u64,
        entry: Option<jargon_domain::session_entry::ModeEntry>,
    },
    /// Hold-mode Command press: the same cycle binding as `HeldStart`, so the
    /// release ends exactly the contextual session this press began.
    HeldContextualStart(u64),
    HeldStop(u64),
    Stop,
    Cancel,
    ChooseDestination,
    IncludeSelection,
    ReplySelection,
    Screenshot,
    Ocr,
    IncludeWindow,
    RefreshWindow,
    PrivacyPurge(crate::privacy_diagnostics::PurgeCause),
    Quit,
}
#[derive(Clone)]
pub struct ShellCallbacks {
    pub on_action: Arc<dyn Fn(ShellAction) + Send + Sync>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum LoginItemStatus {
    NotRegistered,
    Enabled,
    RequiresApproval,
    Unavailable,
}
#[derive(Debug, Clone, Serialize, JsonSchema, TS)]
pub struct ShellStatus {
    pub shortcut: String,
    pub shortcut_registered: bool,
    pub shortcut_error: Option<String>,
    pub plain_shortcut_registered: bool,
    pub prompt_shortcut_registered: bool,
    pub mode_shortcut_error: Option<String>,
    pub contextual_shortcut_registered: bool,
    pub contextual_shortcut_error: Option<String>,
    pub contextual_label: Option<String>,
    pub contextual_session: Option<DictationKey>,
    pub cancel_shortcut_error: Option<String>,
    pub panel_error: Option<String>,
    pub login_status: LoginItemStatus,
    pub jargon_available: bool,
    /// Keycaps of printable keys on the current keyboard layout, by stored key
    /// name ("Semicolon" -> "ö"), so labels match what the keys type.
    pub key_labels: std::collections::BTreeMap<String, String>,
}
#[derive(Clone)]
pub struct Shell {
    shared: Arc<Shared>,
}
struct Shared {
    app: AppHandle,
    tx: mpsc::Sender<Command>,
    status: Mutex<ShellStatus>,
    callbacks: ShellCallbacks,
    suspended: AtomicBool,
    panel_epoch: AtomicU64,
    context_cancel: Mutex<Option<Arc<AtomicBool>>>,
    jargon_available: AtomicBool,
    /// The native key tap is installed and receiving events.
    tap_live: AtomicBool,
    /// The newest capture meter. Meters arrive at audio rate; a worker that falls
    /// behind skips to the latest instead of queueing every one.
    meter: Latest<CaptureMeter>,
}
/// One waiting value that a newer one replaces. Only a put into an empty slot
/// needs to wake the reader; until it takes the value, later puts overwrite it.
struct Latest<T>(Mutex<Option<T>>);
impl<T> Latest<T> {
    fn new() -> Self {
        Self(Mutex::new(None))
    }
    /// Stores `value`; true when the slot was empty, so the reader must be woken.
    fn put(&self, value: T) -> bool {
        self.lock().replace(value).is_none()
    }
    fn take(&self) -> Option<T> {
        self.lock().take()
    }
    fn lock(&self) -> MutexGuard<'_, Option<T>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}
enum Command {
    Update(
        DictationPhase,
        u32,
        u32,
        Option<DictationKey>,
        Option<(String, String)>,
    ),
    /// A meter is waiting in `Shared::meter`.
    Meter,
    Hotkey(u32, ShortcutState),
    /// The native key tap matched (binding slot, edge) for a shortcut Carbon cannot express.
    Key(usize, chord::Edge),
    Menu(String),
    /// jargon://dictation/<verb>, already parsed, opted in and debounced.
    External(crate::external::Verb),
    Configure(Box<Preferences>, mpsc::Sender<Result<ShellStatus, String>>),
    Capture(bool),
    Reset,
    Resume,
    JargonAvailable(bool),
    LastTranscript(bool),
    ContextLabel(Option<String>, Option<DictationKey>, u64),
    /// Mode of the session that just began (generation, mode), from the runtime.
    SessionMode(u32, PillMode),
    Delivered(crate::pill::Delivery),
    /// Whether the session's prepared model request carries a window screenshot.
    Screenshot(bool),
    Shutdown,
}
static NATIVE_SHELL: OnceLock<Shell> = OnceLock::new();
/// Settings is opened on the main thread; callers on any other thread go through here.
pub fn open_settings_on_main_thread(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = open_settings(handle);
    });
}
pub fn open_settings(app: AppHandle) -> Result<(), String> {
    // Explicit user action only. Quiet/background launch creates no WebView.
    let window = if let Some(window) = app.get_webview_window("main") {
        window
    } else {
        let builder = tauri::WebviewWindowBuilder::new(
            &app,
            "main",
            tauri::WebviewUrl::App("index.html".into()),
        )
        .title("Jargon")
        .inner_size(960.0, 730.0)
        .min_inner_size(760.0, 620.0);
        // Unified title bar (System Settings style): the sidebar runs to the
        // top edge under the traffic lights; drag regions are marked in the UI.
        #[cfg(target_os = "macos")]
        let builder = builder
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true);
        builder.build().map_err(|e| e.to_string())?
    };
    window.show().map_err(|e| e.to_string())?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}
impl Shell {
    /// Install global-shortcut in the root Builder before calling this on setup/main.
    /// Initial registration happens on the shell worker. It never starts capture.
    pub fn install(
        app: &AppHandle,
        prefs: &Preferences,
        callbacks: ShellCallbacks,
    ) -> Result<Self, String> {
        // The panel and the sleep/lock observers behind the privacy purge can only
        // be created there; failing here beats running without them.
        #[cfg(target_os = "macos")]
        if !native::is_main_thread() {
            return Err("The native shell must be installed on the main thread.".into());
        }
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            app: app.clone(),
            tx,
            status: Mutex::new(ShellStatus {
                shortcut: prefs.dictation_shortcut.clone(),
                shortcut_registered: false,
                shortcut_error: None,
                plain_shortcut_registered: false,
                prompt_shortcut_registered: false,
                mode_shortcut_error: None,
                contextual_shortcut_registered: false,
                contextual_shortcut_error: None,
                contextual_label: None,
                contextual_session: None,
                cancel_shortcut_error: None,
                panel_error: None,
                login_status: read_login(),
                jargon_available: false,
                key_labels: Default::default(),
            }),
            callbacks,
            suspended: AtomicBool::new(false),
            panel_epoch: AtomicU64::new(0),
            context_cancel: Mutex::new(None),
            jargon_available: AtomicBool::new(false),
            tap_live: AtomicBool::new(false),
            meter: Latest::new(),
        });
        let shell = Self { shared };
        let menu = MenuItems::build(app, shell.shared.tx.clone())?;
        if let Err(error) = build_panel(app) {
            shell.status_mut().panel_error = Some(error);
        }
        let prefs = prefs.clone();
        let worker = shell.clone();
        std::thread::Builder::new()
            .name("jargon-shell".into())
            .spawn(move || Worker::start(worker, menu, prefs).run(rx))
            .map_err(|e| e.to_string())?;
        if NATIVE_SHELL.set(shell.clone()).is_err() {
            return Err("The native shell is already installed.".into());
        }
        #[cfg(target_os = "macos")]
        if !native::install_shell_observers(native_event) {
            return Err(
                "The sleep and lock observers must be installed on the main thread.".into(),
            );
        }
        shell.refresh_key_labels();
        Ok(shell)
    }
    /// Re-read the keyboard layout's keycaps on the main thread (macOS reads
    /// input sources there) and republish the status when they changed.
    pub fn refresh_key_labels(&self) {
        // The settings page polls the status; the layout is re-read at most
        // every few seconds.
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|at| at.elapsed() < Duration::from_secs(3)) {
                return;
            }
            *last = Some(Instant::now());
        }
        let shell = self.clone();
        let _ = self.shared.app.run_on_main_thread(move || {
            let labels = read_key_labels();
            if labels != keys::layout_labels() {
                keys::set_layout_labels(labels);
                shell.publish_status();
            }
        });
    }
    pub fn update(&self, snapshot: &DictationSnapshot) {
        let _ = self.shared.tx.send(Command::Update(
            snapshot.phase.clone(),
            snapshot.generation,
            snapshot.event_sequence,
            snapshot.session.clone(),
            snapshot
                .error
                .as_ref()
                .map(|e| (e.code.clone(), e.message.chars().take(512).collect())),
        ));
    }
    /// Scalar meter data only; never PCM or transcript text. Root forwards its real capture meter.
    pub fn update_meter(&self, meter: &CaptureMeter) {
        if self.shared.meter.put(meter.clone()) {
            let _ = self.shared.tx.send(Command::Meter);
        }
    }
    pub fn status(&self) -> ShellStatus {
        let mut status = self
            .shared
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        status.login_status = read_login();
        status.key_labels = keys::layout_labels()
            .into_iter()
            .filter_map(|(code, label)| Some((keys::key_by_code(code)?.name.to_string(), label)))
            .collect();
        status
    }
    /// Call from spawn_blocking, never Tauri's UI thread. Native registration is
    /// applied before persistence; configure(previous) rolls back a failed save.
    pub fn configure(&self, prefs: &Preferences) -> Result<ShellStatus, String> {
        prefs.validate().map_err(|e| e.to_string())?;
        let (tx, rx) = mpsc::channel();
        self.shared
            .tx
            .send(Command::Configure(Box::new(prefs.clone()), tx))
            .map_err(|_| "Native shell stopped.")?;
        rx.recv().map_err(|_| "Native shell stopped.")?
    }
    /// Releases the global hotkeys while the settings recorder listens, so the
    /// current combination reaches the page instead of starting dictation.
    /// Always self-restores after CAPTURE_LIMIT even if the page never reports.
    pub fn set_capture(&self, active: bool) {
        let _ = self.shared.tx.send(Command::Capture(active));
    }
    /// An external start/stop/toggle request. It joins the same queue as the menu
    /// and hotkeys, so the session and permission gates are the ones they use.
    pub fn external(&self, verb: crate::external::Verb) {
        let _ = self.shared.tx.send(Command::External(verb));
    }
    pub(crate) fn context_capture_cancellation(
        &self,
        epoch: u64,
    ) -> Result<Arc<AtomicBool>, String> {
        let mut slot = self
            .shared
            .context_cancel
            .lock()
            .map_err(|_| "Context cancellation unavailable.")?;
        if self.context_capture_epoch() != Some(epoch) {
            return Err("Context capture was cancelled.".into());
        }
        if let Some(old) = slot.take() {
            old.store(true, Ordering::Release);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some(cancel.clone());
        Ok(cancel)
    }
    pub(crate) fn context_capture_epoch(&self) -> Option<u64> {
        (!self.shared.suspended.load(Ordering::Acquire))
            .then(|| self.shared.panel_epoch.load(Ordering::Acquire))
    }
    pub fn set_contextual_label(&self, label: Option<String>, session: Option<DictationKey>) {
        let _ = self.shared.tx.send(Command::ContextLabel(
            label,
            session,
            self.shared.panel_epoch.load(Ordering::Acquire),
        ));
    }
    /// Tells the pill which mode the session just begun belongs to (bar color).
    /// The runtime knows this authoritatively; call it right after the session
    /// begins, before its first snapshot is published.
    pub fn set_session_mode(&self, generation: u32, mode: PillMode) {
        let _ = self.shared.tx.send(Command::SessionMode(generation, mode));
    }
    /// Brief pill confirmation after delivery (inserted, copied, failed). Send it
    /// before dismissing the session so the confirmation, not Idle, is shown.
    pub fn delivered(&self, delivery: crate::pill::Delivery) {
        let _ = self.shared.tx.send(Command::Delivered(delivery));
    }
    /// Whether the session's prepared model request carries a window screenshot; the pill
    /// shows it while that request is in flight and on the delivery it produces.
    pub fn set_request_screenshot(&self, screenshot: bool) {
        let _ = self.shared.tx.send(Command::Screenshot(screenshot));
    }
    /// Whether the tray can offer the draft that a new recording replaced.
    pub fn set_last_transcript(&self, available: bool) {
        let _ = self.shared.tx.send(Command::LastTranscript(available));
    }
    pub fn set_jargon_available(&self, available: bool) {
        self.shared
            .jargon_available
            .store(available, Ordering::Release);
        let _ = self.shared.tx.send(Command::JargonAvailable(available));
    }
    /// Root must also invalidate/purge its authority. The callback asks for this
    /// for OS lock/sleep/display events; hiding alone cannot cancel capture.
    pub fn hide_and_reset(&self) {
        self.shared.panel_epoch.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut slot) = self.shared.context_cancel.lock() {
            if let Some(cancel) = slot.take() {
                cancel.store(true, Ordering::Release);
            }
        }
        panel_visibility(&self.shared.app, false);
        let _ = self.shared.tx.send(Command::Reset);
    }
    pub fn shutdown(&self) {
        let _ = self.shared.app.run_on_main_thread(|| {
            #[cfg(target_os = "macos")]
            native::destroy_panel();
        });
        self.shared.suspended.store(true, Ordering::Release);
        self.hide_and_reset();
        let _ = self.shared.tx.send(Command::Shutdown);
    }
    fn status_mut(&self) -> MutexGuard<'_, ShellStatus> {
        self.shared.status.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn publish_status(&self) {
        let _ = self.shared.app.emit("shell-status-v1", self.status());
    }
}

#[cfg(test)]
mod tests;
