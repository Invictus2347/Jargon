//! The bound foreground source: window-text fallback, the frozen reply source and its expiry.
use super::*;

/// Bytes of window transcript a route can take. The policy, schema and framing use about 2,400
/// tokens before any evidence, and the transcript is partly repeated in the reply grounding, so
/// a small-context model gets a short transcript and a large one the full budget.
pub(in crate::runtime) fn window_render_bytes(context_tokens: u32, output_tokens: u32) -> usize {
    let room = context_tokens
        .saturating_sub(output_tokens)
        .saturating_sub(2400) as usize;
    (room * 9 / 4).clamp(
        jargon_insertion::thread_extract::MIN_RENDER_BYTES,
        jargon_insertion::thread_extract::MAX_RENDER_CEILING,
    )
}
/// The window-text fallback either found text or went straight to the screenshot.
pub(super) enum Fallback {
    Text(String),
    ImageOnly(String),
}
pub(super) struct SourceLease(*mut std::ffi::c_void);
#[cfg(target_os = "macos")]
extern "C" {
    fn jargon_context_source_bind() -> *mut std::ffi::c_void;
    fn jargon_context_source_current(source: *mut std::ffi::c_void) -> bool;
    fn jargon_context_source_free(source: *mut std::ffi::c_void);
}
impl SourceLease {
    pub(super) fn bind() -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: takes no arguments; returns a heap source the lease now owns, or null when
            // Accessibility is not trusted or no foreign focused element is found.
            let raw = unsafe { jargon_context_source_bind() };
            if !raw.is_null() {
                return Ok(Self(raw));
            }
        }
        Err("The foreground source cannot be bound. Enter the message manually.".into())
    }
    pub(super) fn current(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: `self.0` is the non-null source `bind` returned and is freed only on drop;
            // the native side reads it without taking ownership.
            unsafe { jargon_context_source_current(self.0) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }
}
impl Drop for SourceLease {
    fn drop(&mut self) {
        // SAFETY: the lease owns `self.0` from `bind` and frees it exactly once, here.
        #[cfg(target_os = "macos")]
        unsafe {
            jargon_context_source_free(self.0);
        }
    }
}
impl Runtime {
    /// Only an empty eligible selection reaches here: the focused window's text is read from the
    /// same bound source before the same deadline.
    pub(super) fn window_text_fallback(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
        source: &SourceLease,
        deadline: Instant,
        press: PressFacts,
    ) -> Result<Fallback, ContextFailure> {
        let connection = self.context_connection(app)?;
        let work = {
            let mut a = self.authority()?;
            if !a.coordinator.is_current(key)
                || a.cancellation.is_cancelled()
                || Instant::now() >= deadline
                || !source.current()
            {
                return Err("Context capture cancelled or source changed.".into());
            }
            a.selection.clear();
            a.window.grant = Some(connection.clone());
            let consent = a.window.consent(Some(&connection));
            a.window.policy = a
                .window
                .policy
                .clone()
                .with_render_bytes(self.render_budget());
            let policy = a.window.policy.clone();
            a.window
                .state
                .begin_session_capture(
                    key,
                    jargon_insertion::window_context::WindowMode::Jargonize,
                    policy,
                    consent,
                )
                .map_err(|e| e.message().to_string())?
        };
        let ax_started = Instant::now();
        let result = work.run_before_while(deadline, &|| start.current(app) && source.current());
        jargon_latency::record(jargon_latency::Span::ContextAx, ax_started);
        if !source.current() || Instant::now() >= deadline {
            return Err("Context source changed or collection timed out.".into());
        }
        let latest = self.context_connection(app)?;
        let mut a = self.authority()?;
        if !a.coordinator.is_current(key) || a.cancellation.is_cancelled() || latest != connection {
            return Err("Context capture cancelled or connection changed.".into());
        }
        let consent = a.window.consent(Some(&latest));
        let policy = a.window.policy.clone();
        let view = a
            .window
            .state
            .finish_capture(result, key, &policy, consent.as_ref())
            .map_err(|e| e.message().to_string())?;
        if view.phase != jargon_domain::window_context::WindowContextPhase::Ready {
            let message = view
                .error_message
                .unwrap_or("Readable source unavailable. Enter a message manually.".into());
            // An app that exposes no readable text (Electron, a canvas, a custom editor) is
            // read from a screenshot of the same window when the model reads images. A model
            // that cannot has nothing to work from, so Command stops here and says so.
            if thin_ax(view.error) {
                drop(a);
                let input = command_vision::decide(
                    press.vision,
                    false,
                    press.screen_recording,
                    press.image_sharing,
                )
                .map_err(command_vision::refusal_fault)?;
                debug_assert_eq!(input, CommandInput::ImageOnly);
                let label = self
                    .capture_contextual_image_only(app, key, start, ImageMode::Only)
                    .map(|label| {
                        label.replace(
                            "screenshot",
                            "screenshot (this app shares no readable text)",
                        )
                    })
                    .map_err(no_text_failure)?;
                return Ok(Fallback::ImageOnly(label));
            }
            return Err(message.into());
        }
        let app = view
            .preview
            .as_ref()
            .map(|p| p.source_app.as_str())
            .unwrap_or("source");
        Ok(Fallback::Text(format!(
            "Jargon · window text · {app} · {}",
            connection.model
        )))
    }
    pub(super) fn freeze_reply_source(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
    ) -> Result<(jargon_domain::reply::NativeReplySnapshot, bool), ContextFailure> {
        // The shortcut is an explicit contextual reply entry. Capture setup authorizes
        // local reading; a current remote Context grant (if remote) is still required.
        self.contextual_text_consent(app)?;
        let connection = self.context_connection(app)?;
        let reply_connection = self.reply_connection(app)?;
        let mut a = self.authority()?;
        if !a.coordinator.is_current(key) || a.cancellation.is_cancelled() || !start.current(app) {
            return Err("Reply capture was cancelled.".into());
        }
        let from_selection = a.selection.state.requested_for(key);
        let snapshot = if from_selection {
            let consent = a.selection.consent(Some(&connection));
            let policy = a.selection.policy.clone();
            a.selection
                .state
                .freeze(
                    key,
                    jargon_insertion::selection_context::SelectionMode::Jargonize,
                    &policy,
                    consent.as_ref(),
                )
                .and_then(|f| {
                    f.for_dispatch(
                        key,
                        jargon_insertion::selection_context::SelectionMode::Jargonize,
                        &policy,
                        consent.as_ref(),
                    )
                })
                .and_then(|e| e.into_reply_snapshot("Selected source message".into()))
                .map_err(|e| e.message().to_string())?
        } else {
            let consent = a.window.consent(Some(&connection));
            let policy = a.window.policy.clone();
            a.window
                .state
                .freeze(
                    key,
                    jargon_insertion::window_context::WindowMode::Jargonize,
                    &policy,
                    consent.as_ref(),
                )
                .and_then(|f| {
                    f.for_dispatch(
                        key,
                        jargon_insertion::window_context::WindowMode::Jargonize,
                        &policy,
                        consent.as_ref(),
                    )
                })
                .and_then(|e| e.into_reply_snapshot("Focused source message".into()))
                .map_err(|e| e.message().to_string())?
        };
        a.reply.grant = Some(reply_connection);
        Ok((snapshot, from_selection))
    }
    /// When the bound reply source expires, the request and any mapped context built on it go.
    pub(super) fn expire_reply_source(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        source_id: String,
    ) -> Result<(), ContextFailure> {
        let deadline = self
            .authority()
            .ok()
            .and_then(|a| a.reply.state.source_deadline(&source_id))
            .ok_or("Reply source changed.")?;
        let rt = self.clone();
        let handle = app.clone();
        let bound = key.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep_until(deadline.into()).await;
            if let Ok(mut a) = rt.authority() {
                if a.contextual.active(&bound) && a.reply.state.expire_source(&source_id) {
                    a.invocation.revoke();
                    if let Some(current) = a.coordinator.snapshot().session {
                        a.selection.state.invalidate_for_edit(&current);
                        a.window.state.invalidate_for_edit(&current);
                        a.composition.clear();
                    }
                }
            }
            rt.publish(&handle);
        });
        Ok(())
    }
    /// Transcript size for the connected model; the default when its limits are not known yet.
    pub(super) fn render_budget(&self) -> usize {
        self.rewrite_connection()
            .map(|c| window_render_bytes(c.context_tokens, c.output_tokens))
            .unwrap_or(jargon_insertion::thread_extract::MAX_RENDER_BYTES)
    }
}
