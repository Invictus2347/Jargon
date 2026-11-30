//! Tray menu items and the view applied to them.
use super::{Command, ShellAction};
use jargon_domain::dictation::DictationPhase;
use std::sync::mpsc;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{TrayIcon, TrayIconBuilder},
    AppHandle,
};

pub(super) struct MenuItems {
    action: MenuItem<tauri::Wry>,
    destination: MenuItem<tauri::Wry>,
    selection: MenuItem<tauri::Wry>,
    window_context: MenuItem<tauri::Wry>,
    refresh_window: MenuItem<tauri::Wry>,
    /// OCR, screenshot and reply-from-selection: they act on a ready draft only,
    /// so they are enabled only while one exists.
    draft_context: [MenuItem<tauri::Wry>; 3],
    /// Copies the draft a new recording replaced; enabled only while one is kept.
    last_transcript: MenuItem<tauri::Wry>,
    _tray: TrayIcon<tauri::Wry>,
}
impl MenuItems {
    /// Builds the tray icon and its menu; each chosen item is queued for the worker.
    pub(super) fn build(app: &AppHandle, tx: mpsc::Sender<Command>) -> Result<Self, String> {
        let item = |id: &str, text: &str, enabled: bool| {
            MenuItem::with_id(app, id, text, enabled, None::<&str>).map_err(|e| e.to_string())
        };
        let action = item("shell-record", "Start dictation", true)?;
        let destination = item("shell-destination", "Use focused field for draft", false)?;
        let window_context = item(
            "shell-window",
            "Include focused visible text as context",
            false,
        )?;
        let refresh_window = item(
            "shell-window-refresh",
            "Refresh focused visible text context",
            false,
        )?;
        let ocr = item("shell-ocr", "Read focused window with local OCR", false)?;
        let screenshot = item("shell-screenshot", "Use focused window screenshot", false)?;
        let contextual = item("shell-contextual", "Use screen context", true)?;
        let reply_selection = item(
            "shell-reply-selection",
            "Draft reply from selected text",
            false,
        )?;
        let selection = item("shell-selection", "Include selected text as context", false)?;
        let settings = item("shell-settings", "Open Settings and Review…", true)?;
        let last_transcript = item("shell-copy-last", "Copy last transcript", false)?;
        let quit = item("shell-quit", "Quit Jargon", true)?;
        let separator = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
        let menu = Menu::with_items(
            app,
            &[
                &action,
                &contextual,
                &destination,
                &selection,
                &reply_selection,
                &screenshot,
                &ocr,
                &window_context,
                &refresh_window,
                &last_transcript,
                &separator,
                &settings,
                &quit,
            ],
        )
        .map_err(|e| e.to_string())?;
        let tray = TrayIconBuilder::with_id("jargon-tray")
            .icon(Image::new_owned(
                include_bytes!(concat!(env!("OUT_DIR"), "/tray.rgba")).to_vec(),
                44,
                44,
            ))
            .icon_as_template(true)
            .tooltip("Jargon")
            .menu(&menu)
            .on_menu_event(move |_, event| {
                let _ = tx.send(Command::Menu(event.id().as_ref().to_string()));
            })
            .build(app)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            action,
            destination,
            selection,
            window_context,
            refresh_window,
            draft_context: [ocr, screenshot, reply_selection],
            last_transcript,
            _tray: tray,
        })
    }
    pub(super) fn show(&self, view: MenuView) {
        let _ = self.destination.set_enabled(view.ready);
        let _ = self.selection.set_enabled(view.ready);
        let _ = self.window_context.set_enabled(view.ready);
        let _ = self.refresh_window.set_enabled(view.ready);
        for (index, item) in self.draft_context.iter().enumerate() {
            let _ = item.set_enabled(view.ready && (index != 1 || view.images));
        }
        let _ = self.action.set_text(view.action);
    }
    /// Every draft item and the last-transcript item off, as after a privacy reset.
    pub(super) fn disable(&self) {
        let _ = self.destination.set_enabled(false);
        let _ = self.selection.set_enabled(false);
        let _ = self.window_context.set_enabled(false);
        let _ = self.refresh_window.set_enabled(false);
        for item in &self.draft_context {
            let _ = item.set_enabled(false);
        }
        let _ = self.last_transcript.set_enabled(false);
    }
    pub(super) fn set_last_transcript(&self, available: bool) -> tauri::Result<()> {
        self.last_transcript.set_enabled(available)
    }
}
/// What the tray menu shows for a dictation phase. Compared before applying so a
/// repeated snapshot costs no main-thread round trips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MenuView {
    /// Draft actions (destination, selection, window, OCR, reply) are offered.
    ready: bool,
    /// The active rewriter takes images, so the screenshot item is offered.
    images: bool,
    pub(super) action: &'static str,
}
impl MenuView {
    pub(super) fn of(phase: &DictationPhase, images: bool) -> Self {
        Self {
            ready: *phase == DictationPhase::Ready,
            images,
            action: match phase {
                DictationPhase::RequestingPermission
                | DictationPhase::Arming
                | DictationPhase::LoadingModel => "Cancel starting microphone",
                DictationPhase::Recording => "Stop dictation",
                DictationPhase::Transcribing => "Cancel transcription",
                DictationPhase::Ready => "Review draft\u{2026}",
                _ => "Start dictation",
            },
        }
    }
}
#[derive(Default)]
pub(super) struct MenuSync {
    applied: Option<MenuView>,
}
impl MenuSync {
    /// The view to apply, or None when the menu already shows it.
    pub(super) fn next(&mut self, view: MenuView) -> Option<MenuView> {
        if self.applied == Some(view) {
            return None;
        }
        self.applied = Some(view);
        Some(view)
    }
    /// The menu was changed behind this tracker's back; apply the next view in full.
    pub(super) fn forget(&mut self) {
        self.applied = None;
    }
}
pub(super) fn menu_action(phase: &DictationPhase) -> Option<ShellAction> {
    match phase {
        DictationPhase::Recording => Some(ShellAction::Stop),
        DictationPhase::RequestingPermission
        | DictationPhase::LoadingModel
        | DictationPhase::Arming
        | DictationPhase::Transcribing => Some(ShellAction::Cancel),
        DictationPhase::Ready => None,
        _ => Some(ShellAction::Start),
    }
}
