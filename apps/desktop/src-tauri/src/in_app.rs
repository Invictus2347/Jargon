//! Dictation delivered into Jargon's own window. The insertion backend never
//! targets its own process, so when Jargon is frontmost the webview types the
//! text into its focused field and reports back. No reply in time means "not
//! inserted" and the caller copies instead.
//!
//! A field marked `data-dictation-keep-session` (first-run practice) asks the
//! runtime to keep the finished session open so it can still be rewritten.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Mutex,
};
use std::time::Duration;
use tauri::{Emitter, Manager};

static NEXT: AtomicU64 = AtomicU64::new(0);
static PENDING: Mutex<Option<(u64, mpsc::SyncSender<InApp>)>> = Mutex::new(None);
const REPLY_TIMEOUT: Duration = Duration::from_millis(600);

/// What the webview did with the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InApp {
    NotInserted,
    Inserted,
    /// Inserted into a field that still needs the session (practice rewrite).
    InsertedKeepSession,
}

impl InApp {
    pub fn from_reply(inserted: bool, keep_session: bool) -> Self {
        match (inserted, keep_session) {
            (false, _) => InApp::NotInserted,
            (true, false) => InApp::Inserted,
            (true, true) => InApp::InsertedKeepSession,
        }
    }
}

/// True while Jargon's own window is the one the user is typing in.
pub fn frontmost(app: &tauri::AppHandle) -> bool {
    app.get_webview_window("main").is_some_and(|window| {
        window.is_focused().unwrap_or(false) && window.is_visible().unwrap_or(false)
    })
}

/// Blocks up to `REPLY_TIMEOUT`. Call from a worker thread, never the UI thread.
pub fn insert(app: &tauri::AppHandle, text: &str) -> InApp {
    if !frontmost(app) {
        return InApp::NotInserted;
    }
    let request = NEXT.fetch_add(1, Ordering::AcqRel) + 1;
    let (tx, rx) = mpsc::sync_channel(1);
    if let Ok(mut pending) = PENDING.lock() {
        *pending = Some((request, tx));
    } else {
        return InApp::NotInserted;
    }
    let sent = app
        .emit_to(
            "main",
            "dictation-insert-v1",
            serde_json::json!({ "request": request, "text": text }),
        )
        .is_ok();
    let outcome = if sent {
        rx.recv_timeout(REPLY_TIMEOUT).unwrap_or(InApp::NotInserted)
    } else {
        InApp::NotInserted
    };
    if let Ok(mut pending) = PENDING.lock() {
        if pending.as_ref().is_some_and(|(id, _)| *id == request) {
            *pending = None;
        }
    }
    outcome
}

/// The webview's answer to the latest `dictation-insert-v1` request.
#[tauri::command]
pub fn dictation_insert_result(request: u64, inserted: bool, keep_session: Option<bool>) {
    let outcome = InApp::from_reply(inserted, keep_session.unwrap_or(false));
    if let Ok(mut pending) = PENDING.lock() {
        if pending.as_ref().is_some_and(|(id, _)| *id == request) {
            if let Some((_, tx)) = pending.take() {
                let _ = tx.try_send(outcome);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::InApp;

    #[test]
    fn keep_session_only_counts_when_the_text_was_inserted() {
        assert_eq!(InApp::from_reply(false, true), InApp::NotInserted);
        assert_eq!(InApp::from_reply(true, false), InApp::Inserted);
        assert_eq!(InApp::from_reply(true, true), InApp::InsertedKeepSession);
    }
}
