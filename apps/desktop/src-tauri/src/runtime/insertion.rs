//! Native CommitDraft orchestration. Renderer values never confer target proof.
use super::*;
use jargon_domain::commit::CommitGate;
use jargon_domain::json_payload::encode;
use jargon_domain::output::{OutputCommand, OutputView};
use jargon_insertion::{
    AuthorizationDecision, CapturedTarget, FocusIntent, InsertIntent, InsertionReceipt,
    PreparedInsertion, Reason, SelectionPreview,
};
use sha2::{Digest, Sha256};
pub(super) struct OutputState {
    revision: u32,
    target: Option<Arc<CapturedTarget>>,
    reason: Reason,
    selection: Option<SelectionPreview>,
    prepared: Option<(String, PreparedInsertion)>,
    gate: CommitGate,
    receipt: Option<InsertionReceipt>,
    /// App focused at the recording shortcut; generic delivery pastes only into it.
    pub(super) focus: Option<jargon_insertion::AppFocus>,
}
impl Default for OutputState {
    fn default() -> Self {
        Self {
            revision: 0,
            target: None,
            reason: Reason::TargetUnavailable,
            selection: None,
            prepared: None,
            gate: CommitGate::default(),
            receipt: None,
            focus: None,
        }
    }
}
impl OutputState {
    pub(super) fn capture(target: Result<CapturedTarget, Reason>) -> Self {
        match target {
            Ok(target) => Self {
                reason: target.summary().reason,
                target: Some(Arc::new(target)),
                ..Self::default()
            },
            Err(reason) => Self {
                reason,
                ..Self::default()
            },
        }
    }
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
    pub(super) fn invalidate_pending(&mut self) {
        self.prepared = None;
        self.selection = None;
        self.gate.invalidate_pending();
    }
}
impl Runtime {
    /// Right after recognition. Dictate mode delivers the transcript now. Rewrite
    /// mode hands the session to the automatic rewrite, which delivers its result
    /// through the same path; Literal and code-phrase dictations are never
    /// rewritten, so they are delivered as dictated. Returns true when delivered.
    pub(super) fn deliver_after_recognition(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> bool {
        let Ok(settings) = app.state::<crate::settings::SettingsState>().snapshot() else {
            return false;
        };
        let preferences = {
            let Ok(a) = self.authority() else {
                return false;
            };
            a.session_preferences(key, &settings.preferences)
        };
        if preferences.mode == jargon_vault::Mode::Dictate {
            return self.deliver_draft(app, key, None, false);
        }
        // Only a session that recorded no target app can be "in Jargon", so the two blocking
        // main-thread window queries are skipped for the usual case (a recorded target).
        let no_target = self.authority().is_ok_and(|a| a.output.focus.is_none());
        let in_jargon = no_target && crate::in_app::frontmost(app);
        let plan = {
            let Ok(a) = self.authority() else {
                return false;
            };
            if !a.coordinator.is_current(key)
                || a.coordinator.snapshot().phase != DictationPhase::Ready
                || a.contextual.active(key)
            {
                return false;
            }
            after_recognition(
                a.mapping_options.literal || a.code_phrase.is_some(),
                a.output.focus.is_none() && in_jargon,
            )
        };
        match plan {
            AfterRecognition::Deliver => self.deliver_draft(app, key, None, false),
            AfterRecognition::ReviewInJargon => false,
            AfterRecognition::Rewrite => {
                self.begin_auto_rewrite(app, key, false);
                false
            }
        }
    }
    /// Paste the Draft into the app that was focused at Start (copy on refusal),
    /// then finish the session so the shortcut is immediately reusable (unless a
    /// practice field keeps it for its rewrite). Original is never modified.
    /// `note` is a short pill caveat. `screenshot`: the session's model request carried a
    /// window screenshot, which the pill confirmation says. Returns true when delivered. A
    /// Command session delivers only its adopted result, and only into a text field.
    pub(super) fn deliver_draft(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        note: Option<&'static str>,
        screenshot: bool,
    ) -> bool {
        let (focus, text, command) = {
            let Ok(a) = self.authority() else {
                return false;
            };
            let command = a.contextual.inserts(key);
            if !a.coordinator.is_current(key)
                || a.coordinator.snapshot().phase != DictationPhase::Ready
                || (a.contextual.active(key) && !command)
            {
                return false;
            }
            let Ok(text) = a.coordinator.text(key, false) else {
                return false;
            };
            (a.output.focus, text, command)
        };
        let started = Instant::now();
        // No recorded app means Jargon itself was frontmost at Start (the insertion
        // backend never records its own process). Same fast path: type into the
        // focused Jargon field, else copy. Never fall back to the review step.
        let mut keep_session = false;
        let outcome = match focus.as_ref() {
            Some(focus) if command => self.insertion.deliver_into_field(Some(focus), &text),
            // Jargon itself was in front at the Command shortcut: no field to paste into.
            None if command => match self.insertion.copy_explicit(&text) {
                Ok(()) => jargon_insertion::AutoOutcome::Copied(Reason::TargetUnavailable),
                Err(reason) => jargon_insertion::AutoOutcome::Kept(Some(reason)),
            },
            Some(focus) => self.insertion.deliver(Some(focus), &text),
            None => match crate::in_app::insert(app, &text) {
                in_app @ (crate::in_app::InApp::Inserted
                | crate::in_app::InApp::InsertedKeepSession) => {
                    keep_session = in_app == crate::in_app::InApp::InsertedKeepSession;
                    jargon_insertion::AutoOutcome::Pasted {
                        clipboard_restored: true,
                    }
                }
                crate::in_app::InApp::NotInserted => match self.insertion.copy_explicit(&text) {
                    Ok(()) => jargon_insertion::AutoOutcome::Copied(Reason::TargetUnavailable),
                    Err(reason) => jargon_insertion::AutoOutcome::Kept(Some(reason)),
                },
            },
        };
        jargon_latency::record(jargon_latency::Span::Insertion, started);
        if let Some(released) = jargon_latency::release_start() {
            jargon_latency::record(jargon_latency::Span::ReleaseToInserted, released);
        }
        if outcome != jargon_insertion::AutoOutcome::Kept(None) {
            super::diagnostics::record(
                app,
                jargon_domain::diagnostics::DiagnosticStage::Insertion,
                match outcome {
                    jargon_insertion::AutoOutcome::Pasted { .. } => {
                        jargon_domain::diagnostics::DiagnosticOutcome::Succeeded
                    }
                    jargon_insertion::AutoOutcome::Copied(Reason::TargetChanged) => {
                        jargon_domain::diagnostics::DiagnosticOutcome::TargetChanged
                    }
                    jargon_insertion::AutoOutcome::Copied(Reason::PermissionRequired) => {
                        jargon_domain::diagnostics::DiagnosticOutcome::PermissionDenied
                    }
                    _ => jargon_domain::diagnostics::DiagnosticOutcome::Failed,
                },
                super::diagnostics::elapsed(started),
            );
        }
        // A missing (or stale, after a re-signed build) Accessibility grant is the one
        // refusal the user must act on. Setup health reports it for as long as it
        // lasts, and the first one per launch brings Jargon's window forward so the
        // reason and the fix are on screen. System Settings is not opened unasked:
        // with a stale grant it shows Jargon switched on, which explains nothing.
        let refused = outcome == jargon_insertion::AutoOutcome::Copied(Reason::PermissionRequired);
        let shown = ACCESSIBILITY_FIX_SHOWN.fetch_or(refused, std::sync::atomic::Ordering::AcqRel);
        if refused || matches!(outcome, jargon_insertion::AutoOutcome::Pasted { .. }) {
            PASTE_REFUSED.store(refused, std::sync::atomic::Ordering::Release);
        }
        if show_accessibility_fix_once(&outcome, shown) {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let _ = crate::shell::open_settings(handle);
            });
        }
        // The pill confirmation goes out before Dismiss so it is what the user sees.
        if let (Some(delivery), Some(shell)) = (
            pill_delivery(&outcome, note),
            app.try_state::<crate::shell::Shell>(),
        ) {
            shell.set_request_screenshot(screenshot);
            shell.delivered(delivery);
        }
        let finished = matches!(
            outcome,
            jargon_insertion::AutoOutcome::Pasted { .. }
                | jargon_insertion::AutoOutcome::Unconfirmed
                | jargon_insertion::AutoOutcome::Copied(_)
        );
        if dismiss_after_delivery(finished, keep_session) {
            let _ = self.dispatch(app, DictationCommand::Dismiss {});
        }
        finished
    }
    pub(super) fn publish_output(&self, app: &tauri::AppHandle) {
        if let Ok(snapshot) = self.snapshot() {
            if let Some(key) = snapshot.session {
                if let Ok(view) = self.output_view(&key) {
                    let _ = app.emit_to("main", "insertion-status-v1", view);
                }
            }
        }
    }
    fn output_view(&self, key: &DictationKey) -> Result<OutputView, String> {
        let permission = self.insertion.permission_status();
        let a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        let destination = a.output.target.as_ref().map(|t| t.summary().clone());
        Ok(OutputView {
            output_revision: a.output.revision,
            session: key.clone(),
            can_insert: destination.as_ref().is_some_and(|d| d.qualified)
                && !a.output.gate.attempted()
                && permission
                && a.coordinator
                    .text(key, false)
                    .is_ok_and(|text| !text.is_empty()),
            destination,
            selection_preview: a.output.selection.clone(),
            receipt: a.output.receipt.clone(),
            reason_message: a
                .output
                .receipt
                .as_ref()
                .map_or(a.output.reason, |r| r.reason)
                .message()
                .into(),
            permission_granted: permission,
        })
    }
    /// Tray action while a draft is ready: foreground target is captured before
    /// activating Settings/Review, exactly as at the recording shortcut boundary.
    pub(crate) fn choose_output_target(&self, app: &tauri::AppHandle) -> Result<(), String> {
        let reservation = self.reserve_maintenance()?;
        let key = {
            let a = self.authority()?;
            let key = a
                .coordinator
                .snapshot()
                .session
                .ok_or("No draft is ready.")?;
            a.coordinator.text(&key, false).map_err(|e| e.message)?;
            if a.output.gate.attempted() {
                return Err(
                    "An insertion was already attempted. Check the destination first.".into(),
                );
            }
            key
        };
        let target = self.insertion.capture_target();
        {
            let mut a = self.authority()?;
            if a.coordinator.snapshot().generation != reservation.generation() {
                return Err("Destination selection was cancelled.".into());
            }
            a.coordinator.text(&key, false).map_err(|e| e.message)?;
            let next = a
                .output
                .revision
                .checked_add(1)
                .ok_or("Restart Jargon before choosing another target.")?;
            a.output = OutputState::capture(target);
            a.output.revision = next;
        }
        self.publish(app);
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let _ = crate::shell::open_settings(handle);
        })
        .map_err(|_| "Could not reopen review.")?;
        Ok(())
    }
    fn prepare_output(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        replace: bool,
    ) -> Result<String, String> {
        let _reservation = self.reserve_maintenance()?;
        let policy = app
            .state::<crate::settings::SettingsState>()
            .snapshot()?
            .revision;
        let mut a = self.authority()?;
        let text = a.coordinator.text(&key, false).map_err(|e| e.message)?;
        let target = a
            .output
            .target
            .as_ref()
            .ok_or("Choose a destination first, or use Copy.")?;
        if replace && a.output.selection.is_none() {
            return Err("Review the selected text before replacing it.".into());
        }
        let prepared = self
            .insertion
            .prepare(
                target,
                &text,
                if replace {
                    InsertIntent::ReplaceSelectionExplicitly
                } else {
                    InsertIntent::CaretOnly
                },
                FocusIntent::ReturnToRecordedTargetExplicitly,
            )
            .map_err(|e| e.message())?;
        let token = a.output.gate.issue(
            key,
            prepared.text_hash(),
            prepared.target_fingerprint(),
            policy,
            Instant::now(),
        )?;
        a.output.prepared = Some((token.clone(), prepared));
        Ok(token)
    }
    fn commit_output(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        token: String,
    ) -> Result<OutputView, String> {
        let _reservation = self.reserve_maintenance()?;
        let prepared = {
            let mut a = self.authority()?;
            a.coordinator.text(&key, false).map_err(|e| e.message)?;
            match a.output.prepared.take() {
                Some((id, prepared)) if id == token => prepared,
                other => {
                    a.output.prepared = other;
                    return Err("This insertion approval expired or was used.".into());
                }
            }
        };
        let started = Instant::now();
        let receipt = self.insertion.dispatch_once(prepared, || {
            let Ok(settings) = app.state::<crate::settings::SettingsState>().snapshot() else {
                return AuthorizationDecision::Rejected;
            };
            let Ok(mut a) = self.authority() else {
                return AuthorizationDecision::Rejected;
            };
            let Ok(text) = a.coordinator.text(&key, false) else {
                return AuthorizationDecision::Cancelled;
            };
            let Some(target) = a.output.target.as_ref().map(|t| t.fingerprint()) else {
                return AuthorizationDecision::Cancelled;
            };
            if a.output.gate.authorize(
                &token,
                &key,
                Sha256::digest(text.as_bytes()).into(),
                target,
                settings.revision,
                Instant::now(),
            ) {
                AuthorizationDecision::Authorized
            } else {
                AuthorizationDecision::Rejected
            }
        });
        {
            let mut a = self.authority()?;
            a.coordinator.text(&key, false).map_err(|e| e.message)?;
            a.output.gate.invalidate_pending();
            super::diagnostics::record(
                app,
                jargon_domain::diagnostics::DiagnosticStage::Insertion,
                match receipt.outcome {
                    jargon_insertion::Outcome::VerifiedInserted => {
                        jargon_domain::diagnostics::DiagnosticOutcome::Succeeded
                    }
                    _ => match receipt.reason {
                        Reason::CancelledBeforeDispatch => {
                            jargon_domain::diagnostics::DiagnosticOutcome::Cancelled
                        }
                        Reason::PermissionRequired => {
                            jargon_domain::diagnostics::DiagnosticOutcome::PermissionDenied
                        }
                        Reason::TargetChanged | Reason::ProcessExited => {
                            jargon_domain::diagnostics::DiagnosticOutcome::TargetChanged
                        }
                        _ => jargon_domain::diagnostics::DiagnosticOutcome::Failed,
                    },
                },
                super::diagnostics::elapsed(started),
            );
            a.output.receipt = Some(receipt);
            a.output.revision = a.output.revision.saturating_add(1);
        }
        self.publish(app);
        self.output_view(&key)
    }
    fn restore_output_original(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        id: String,
    ) -> Result<OutputView, String> {
        let _reservation = self.reserve_maintenance()?;
        let original = {
            let a = self.authority()?;
            if !a
                .output
                .receipt
                .as_ref()
                .is_some_and(|r| r.operation_id == id && r.original_recovery_available)
            {
                return Err("Original recovery is unavailable. Use Copy Original.".into());
            }
            a.coordinator.text(&key, true).map_err(|e| e.message)?
        };
        let receipt = self.insertion.restore_original_once(&id, &original, || {
            let Ok(a) = self.authority() else {
                return AuthorizationDecision::Rejected;
            };
            if a.coordinator.is_current(&key) {
                AuthorizationDecision::Authorized
            } else {
                AuthorizationDecision::Cancelled
            }
        });
        {
            let mut a = self.authority()?;
            a.coordinator.text(&key, false).map_err(|e| e.message)?;
            a.output.receipt = Some(receipt);
            a.output.revision = a.output.revision.saturating_add(1);
        }
        self.publish(app);
        self.output_view(&key)
    }
}
#[tauri::command]
pub async fn insertion_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: OutputCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        8192,
        "Insertion request is too large.",
        "Unsupported insertion request.",
    )?;
    tauri::async_runtime::spawn_blocking(move || handle_output(&app, command))
        .await
        .map_err(|_| "Insertion operation could not finish.".to_string())?
}
fn handle_output(
    app: &tauri::AppHandle,
    command: OutputCommand,
) -> Result<serde_json::Value, String> {
    let rt = app.state::<Runtime>();
    match command {
        OutputCommand::RequestPermission {} => Ok(serde_json::json!({
            "granted": rt.insertion.request_permission(),
        })),
        OutputCommand::Get { session } => {
            encode(rt.output_view(&session)?, "Could not encode insertion status.")
        }
        OutputCommand::ChooseDestination { session } => choose_destination(app, &rt, &session),
        OutputCommand::PreviewSelection { session } => preview_selection(&rt, &session),
        OutputCommand::Prepare {
            session,
            replace_selection,
        } => Ok(serde_json::json!({
            "token": rt.prepare_output(app, session, replace_selection)?,
        })),
        OutputCommand::Commit { session, token } => encode(
            rt.commit_output(app, session, token)?,
            "Could not encode insertion receipt.",
        ),
        OutputCommand::RestoreOriginal {
            session,
            operation_id,
        } => encode(
            rt.restore_output_original(app, session, operation_id)?,
            "Could not encode recovery receipt.",
        ),
        OutputCommand::ConfirmInserted {
            session,
            operation_id,
        } => confirm_receipt(&rt, &session, &operation_id),
        OutputCommand::RestoreClipboard {
            session,
            operation_id,
            destination_checked: true,
        } => restore_clipboard(&rt, &session, &operation_id),
        OutputCommand::RestoreClipboard { .. } => Err("Check that the destination has finished responding before restoring its prior clipboard.".into()),
    }
}
fn choose_destination(
    app: &tauri::AppHandle,
    rt: &Runtime,
    session: &DictationKey,
) -> Result<serde_json::Value, String> {
    {
        let a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
    }
    if let Some(window) = app.get_webview_window("main") {
        window.hide().map_err(|_| "Could not hide review.")?;
    }
    Ok(serde_json::Value::Null)
}
/// Reads the destination's selection without holding authority, then keeps it only if the
/// destination is unchanged.
fn preview_selection(rt: &Runtime, session: &DictationKey) -> Result<serde_json::Value, String> {
    let target = {
        let a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
        a.output
            .target
            .clone()
            .ok_or("Choose a destination first.")?
    };
    let preview = rt
        .insertion
        .selection_preview(&target)
        .map_err(|e| e.message())?;
    {
        let mut a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
        if a.output
            .target
            .as_ref()
            .is_none_or(|t| t.fingerprint() != target.fingerprint())
        {
            return Err("The destination changed.".into());
        }
        a.output.selection = Some(preview);
        a.output.revision = a.output.revision.saturating_add(1);
    }
    encode(
        rt.output_view(session)?,
        "Could not encode selection review.",
    )
}
/// Confirms the insertion or restores the prior clipboard for the current receipt only.
/// The user confirmed the text arrived; the receipt records it.
fn confirm_receipt(
    rt: &Runtime,
    session: &DictationKey,
    operation_id: &str,
) -> Result<serde_json::Value, String> {
    settle_receipt(rt, session, operation_id, || {
        rt.insertion.confirm_inserted(operation_id)
    })
}
/// Restores the clipboard the insertion replaced, while the receipt is still current.
fn restore_clipboard(
    rt: &Runtime,
    session: &DictationKey,
    operation_id: &str,
) -> Result<serde_json::Value, String> {
    settle_receipt(rt, session, operation_id, || {
        rt.insertion.restore_clipboard_authorized(operation_id, || {
            let Ok(a) = rt.authority() else {
                return AuthorizationDecision::Rejected;
            };
            if a.coordinator.is_current(session)
                && a.output
                    .receipt
                    .as_ref()
                    .is_some_and(|r| r.operation_id == operation_id)
            {
                AuthorizationDecision::Authorized
            } else {
                AuthorizationDecision::Cancelled
            }
        })
    })
}
/// Applies `settle` to the session's current receipt and records the result.
fn settle_receipt(
    rt: &Runtime,
    session: &DictationKey,
    operation_id: &str,
    settle: impl FnOnce() -> Result<InsertionReceipt, Reason>,
) -> Result<serde_json::Value, String> {
    let _reservation = rt.reserve_maintenance()?;
    {
        let a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
        if a.output
            .receipt
            .as_ref()
            .is_none_or(|r| r.operation_id != operation_id)
        {
            return Err("This receipt is no longer current.".into());
        }
    }
    let receipt = settle().map_err(|e| e.message())?;
    {
        let mut a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
        a.output.receipt = Some(receipt);
        a.output.revision = a.output.revision.saturating_add(1);
    }
    encode(
        rt.output_view(session)?,
        "Could not encode recovery receipt.",
    )
}

static ACCESSIBILITY_FIX_SHOWN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static PASTE_REFUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The latest dictation was copied, not typed, because Accessibility is missing.
/// Setup health uses it to say where those words went.
pub(super) fn paste_refused() -> bool {
    PASTE_REFUSED.load(std::sync::atomic::Ordering::Acquire)
}

/// Bring Jargon's window (Setup health) forward the first time a launch fails to
/// paste for lack of the grant. Later refusals only copy and flash, so it never nags.
fn show_accessibility_fix_once(
    outcome: &jargon_insertion::AutoOutcome,
    already_shown: bool,
) -> bool {
    !already_shown && *outcome == jargon_insertion::AutoOutcome::Copied(Reason::PermissionRequired)
}

/// A delivered session ends so the shortcut is reusable, except when the Jargon
/// field it landed in still needs it: first-run practice rewrites that session.
fn dismiss_after_delivery(finished: bool, keep_session: bool) -> bool {
    finished && !keep_session
}

/// What Rewrite mode does with a finished transcript.
#[derive(Debug, PartialEq, Eq)]
enum AfterRecognition {
    /// Rewrite, then deliver the result to the app that was focused.
    Rewrite,
    /// Deliver as dictated: Literal and exact code phrases are never rewritten.
    Deliver,
    /// Dictated into Jargon's own window: its review and practice flows own it.
    ReviewInJargon,
}
fn after_recognition(verbatim: bool, dictated_into_jargon: bool) -> AfterRecognition {
    match (verbatim, dictated_into_jargon) {
        (true, _) => AfterRecognition::Deliver,
        (false, true) => AfterRecognition::ReviewInJargon,
        (false, false) => AfterRecognition::Rewrite,
    }
}

/// Pill confirmation for a delivery outcome. Short enough for the pill. A note
/// ("rewrite skipped") yields to the more urgent reason the text was copied.
fn pill_delivery(
    outcome: &jargon_insertion::AutoOutcome,
    note: Option<&'static str>,
) -> Option<crate::pill::Delivery> {
    use crate::pill::Delivery;
    use jargon_insertion::AutoOutcome;
    Some(match outcome {
        AutoOutcome::Pasted { .. } => note.map_or(Delivery::Inserted, Delivery::InsertedNote),
        AutoOutcome::Copied(Reason::SecureField) => Delivery::Copied(Some("secure field")),
        AutoOutcome::Copied(Reason::TargetChanged) => Delivery::Copied(Some("focus changed")),
        AutoOutcome::Copied(Reason::ReadOnly) => Delivery::Copied(Some("no text field")),
        // Posted but never read: say what to do, never claim Inserted.
        AutoOutcome::Unconfirmed => Delivery::CopiedAction("press \u{2318}V"),
        AutoOutcome::Copied(Reason::PermissionRequired) => {
            Delivery::CopiedAction("allow Accessibility to paste")
        }
        AutoOutcome::Copied(Reason::ExecutableTarget) => {
            Delivery::Copied(Some("multi-line in terminal"))
        }
        AutoOutcome::Copied(_) => Delivery::Copied(note),
        AutoOutcome::Kept(Some(_)) => Delivery::Failed("Couldn't paste or copy"),
        AutoOutcome::Kept(None) => return None,
    })
}

#[cfg(test)]
mod delivery_tests {
    use super::{
        after_recognition, dismiss_after_delivery, pill_delivery, show_accessibility_fix_once,
        AfterRecognition,
    };
    use crate::pill::Delivery;
    use jargon_insertion::{AutoOutcome, Reason};

    /// Root cause of "I spoke and nothing landed": Accessibility was not trusted for
    /// the running build, so every dictation was copied behind a 1.5s pill flash.
    /// The first such refusal per launch must put the reason and the fix on screen.
    #[test]
    fn untrusted_delivery_shows_the_accessibility_fix_once_per_launch() {
        let untrusted = AutoOutcome::Copied(Reason::PermissionRequired);
        assert!(show_accessibility_fix_once(&untrusted, false));
        assert!(!show_accessibility_fix_once(&untrusted, true));
        for other in [
            AutoOutcome::Pasted {
                clipboard_restored: true,
            },
            AutoOutcome::Unconfirmed,
            AutoOutcome::Copied(Reason::TargetChanged),
            AutoOutcome::Copied(Reason::SecureField),
            AutoOutcome::Kept(None),
        ] {
            assert!(!show_accessibility_fix_once(&other, false));
        }
    }

    /// "I speak and the text appears": the pill may say Inserted only when the target
    /// read the paste. Otherwise it names the one thing the user has to do, as a
    /// message that stays up long enough to act on.
    #[test]
    fn the_pill_claims_inserted_only_for_a_read_paste_and_otherwise_says_what_to_do() {
        use jargon_insertion::{ClipboardAfter, PasteReport, Receipt};
        let report = |receipt| PasteReport {
            receipt,
            clipboard: ClipboardAfter::Transcript,
        };
        assert_eq!(
            pill_delivery(&report(Receipt::Read).outcome(), None),
            Some(Delivery::Inserted)
        );
        assert_eq!(
            pill_delivery(&report(Receipt::Missing).outcome(), None),
            Some(Delivery::CopiedAction("press \u{2318}V"))
        );
        // A rewrite caveat never hides that the text did not land.
        assert_eq!(
            pill_delivery(&AutoOutcome::Unconfirmed, Some("rewrite skipped")),
            Some(Delivery::CopiedAction("press \u{2318}V"))
        );
        assert_eq!(
            pill_delivery(&AutoOutcome::Copied(Reason::PermissionRequired), None),
            Some(Delivery::CopiedAction("allow Accessibility to paste"))
        );
    }

    /// A Command result that cannot land in a field is copied, and the pill says why.
    #[test]
    fn command_fallbacks_name_the_reason_on_the_pill() {
        assert_eq!(
            pill_delivery(&AutoOutcome::Copied(Reason::ReadOnly), None),
            Some(Delivery::Copied(Some("no text field")))
        );
        assert_eq!(
            pill_delivery(&AutoOutcome::Copied(Reason::TargetChanged), None),
            Some(Delivery::Copied(Some("focus changed")))
        );
        assert_eq!(
            pill_delivery(&AutoOutcome::Copied(Reason::SecureField), None),
            Some(Delivery::Copied(Some("secure field")))
        );
    }

    #[test]
    fn rewrite_mode_rewrites_hotkey_dictation_into_other_apps() {
        assert_eq!(after_recognition(false, false), AfterRecognition::Rewrite);
    }

    #[test]
    fn literal_and_code_phrase_dictation_is_delivered_as_dictated() {
        // They are never rewritten, so waiting for a review would only strand them.
        assert_eq!(after_recognition(true, false), AfterRecognition::Deliver);
        assert_eq!(after_recognition(true, true), AfterRecognition::Deliver);
    }

    #[test]
    fn dictation_into_jargon_keeps_its_review_and_practice_flow() {
        assert_eq!(
            after_recognition(false, true),
            AfterRecognition::ReviewInJargon
        );
    }

    /// The rewrite goes through the Dictate broker, so its refusals are the same:
    /// a secure field or a focus change is a copy, and the pill says why.
    #[test]
    fn rewritten_text_keeps_the_copy_fallbacks_and_their_reasons() {
        let note = Some("rewrite skipped");
        assert_eq!(
            pill_delivery(&AutoOutcome::Copied(Reason::SecureField), note),
            Some(Delivery::Copied(Some("secure field")))
        );
        assert_eq!(
            pill_delivery(&AutoOutcome::Copied(Reason::TargetChanged), None),
            Some(Delivery::Copied(Some("focus changed")))
        );
        assert_eq!(
            pill_delivery(
                &AutoOutcome::Pasted {
                    clipboard_restored: true
                },
                note
            ),
            Some(Delivery::InsertedNote("rewrite skipped"))
        );
        assert_eq!(
            pill_delivery(
                &AutoOutcome::Pasted {
                    clipboard_restored: true
                },
                None
            ),
            Some(Delivery::Inserted)
        );
    }

    #[test]
    fn delivered_dictation_ends_the_session_so_the_shortcut_is_reusable() {
        assert!(dismiss_after_delivery(true, false));
    }

    #[test]
    fn practice_field_keeps_its_session_composable_for_the_rewrite() {
        // First-run practice rewrites the session it just typed into. Ending it
        // here would make every practice compose fail as a stale session.
        assert!(!dismiss_after_delivery(true, true));
    }

    #[test]
    fn undelivered_text_never_dismisses() {
        assert!(!dismiss_after_delivery(false, false));
        assert!(!dismiss_after_delivery(false, true));
    }
}
