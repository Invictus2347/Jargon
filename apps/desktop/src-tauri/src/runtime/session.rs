//! One dictation from press to draft: start (microphone, context capture), stop,
//! recognition and mapping, retry, cancel, dismiss and draft edits.
use super::authority::{Authority, RetainedAudio, WorkerGuard, SETTLE, SUPERSEDE_SETTLE};
use super::{contextual, copy_text, diagnostics, insertion, phrases, setup, Runtime};
use jargon_capture::AudioBuffer;
use jargon_domain::diagnostics::{DiagnosticOutcome, DiagnosticStage};
use jargon_domain::dictation::*;
use jargon_domain::session_entry::ModeEntry;
use jargon_mappings::{
    CodePhraseOutcome, CodePhraseResult, MappingRepository, ResolveOptions, ResolveResult,
};
use jargon_speech::CancellationToken;
use std::{
    sync::{Arc, MutexGuard},
    time::{Duration, Instant},
};
use tauri::Manager;

/// How long a failed recording stays available to retry.
const RETAINED_AUDIO: Duration = Duration::from_secs(300);
const AMBIGUOUS_MAPPING: &str = "A mapping is ambiguous. Your wording is preserved at the \
    conflict; review or edit before using this draft.";
const REWRITE_UNAVAILABLE: &str =
    "Connect a text model in Providers before using Prompt or Command. Dictation still works.";

enum ResolvedCapture {
    Mapping(ResolveResult),
    Phrase(CodePhraseResult),
}

/// What the thread that opens a new recording's microphone needs.
struct CaptureStart {
    key: DictationKey,
    cancel: CancellationToken,
    device_id: Option<String>,
    literal: bool,
    model: String,
    contextual: Option<contextual::ContextualStart>,
    mode_entry: Option<ModeEntry>,
    key_down: Instant,
}

fn outcome(succeeded: bool) -> DiagnosticOutcome {
    if succeeded {
        DiagnosticOutcome::Succeeded
    } else {
        DiagnosticOutcome::Failed
    }
}

fn speech_outcome<T>(result: &jargon_speech::Result<T>) -> DiagnosticOutcome {
    result
        .as_ref()
        .map_or_else(diagnostics::speech_outcome, |_| {
            DiagnosticOutcome::Succeeded
        })
}

fn mapping_summary(resolved: &ResolveResult) -> MappingSummary {
    MappingSummary {
        applied_count: resolved.applied.len() as u32,
        version_ids: resolved
            .applied
            .iter()
            .map(|m| m.version.version_id.clone())
            .collect(),
        requires_review: !resolved.can_auto_insert,
        notice: (!resolved.conflicts.is_empty()).then(|| AMBIGUOUS_MAPPING.into()),
    }
}

fn unmapped_summary(error: &str) -> MappingSummary {
    MappingSummary {
        applied_count: 0,
        version_ids: vec![],
        requires_review: true,
        notice: Some(format!(
            "Mappings could not be applied. Original is preserved: {error}"
        )),
    }
}

/// Ends the current session's state: what a cancel and a dismiss both drop.
fn end_session_state(a: &mut Authority) {
    a.image.clear();
    a.ocr.clear();
    a.reply.clear();
    a.retry = None;
    a.recognition = None;
    a.audio_deadline = None;
    a.mapping_result = None;
    a.code_phrase = None;
    a.cleanup = None;
    a.output.clear();
    a.composition.clear();
    a.invalidate_screenshot();
    a.invalidate_reply();
    a.selection.clear();
    a.window.clear();
    a.invocation.revoke();
    a.preparation.clear();
    a.contextual.clear();
    a.entry.clear();
    a.mappings = None;
    a.cancellation.cancel();
}

/// Drops the context a start captured when the start does not go through.
fn drop_start_context(a: &mut Authority) {
    a.selection.clear();
    a.window.clear();
    a.image.clear();
    a.reply.clear();
    a.contextual.clear();
    a.entry.clear();
}

impl Runtime {
    pub(crate) fn dispatch(
        &self,
        app: &tauri::AppHandle,
        command: DictationCommand,
    ) -> Result<DictationSnapshot, DictationFault> {
        self.dispatch_with_contextual(app, command, None)
    }

    pub(super) fn dispatch_with_contextual(
        &self,
        app: &tauri::AppHandle,
        command: DictationCommand,
        contextual: Option<contextual::ContextualStart>,
    ) -> Result<DictationSnapshot, DictationFault> {
        self.dispatch_with_entry(app, command, contextual, None)
    }

    pub(crate) fn start_mode(
        &self,
        app: &tauri::AppHandle,
        entry: ModeEntry,
    ) -> Result<DictationSnapshot, DictationFault> {
        let prefs = app
            .state::<crate::settings::SettingsState>()
            .snapshot()
            .map_err(|e| fault("settings", &e))?
            .preferences;
        self.dispatch_with_entry(
            app,
            DictationCommand::Start {
                device_id: prefs.input_device_id,
                literal: false,
            },
            None,
            Some(entry),
        )
    }

    fn dispatch_with_entry(
        &self,
        app: &tauri::AppHandle,
        command: DictationCommand,
        contextual: Option<contextual::ContextualStart>,
        mode_entry: Option<ModeEntry>,
    ) -> Result<DictationSnapshot, DictationFault> {
        self.expire_session();
        let mut a = self.authority().map_err(|_| {
            fault(
                "unavailable",
                "The native session is unavailable. Reopen Jargon.",
            )
        })?;
        let mut copy = None;
        match command {
            DictationCommand::Snapshot {} => {}
            DictationCommand::Start { device_id, literal } => {
                a = self.start(app, a, device_id, literal, contextual, mode_entry)?;
            }
            DictationCommand::Stop { session } => self.stop(app, &mut a, session)?,
            DictationCommand::Retry { session } => self.retry(app, &mut a, &session)?,
            DictationCommand::Cancel { session } => {
                a.coordinator.cancel(&session)?;
                self.end_session(&mut a);
            }
            DictationCommand::Dismiss {} => {
                a.coordinator.dismiss()?;
                self.end_session(&mut a);
            }
            DictationCommand::EditDraft { session, text } => {
                edit_draft(app, &mut a, &session, text)?;
            }
            // `dictation_ipc` answers CopyOriginal from the renderer itself; here both copy
            // the draft.
            DictationCommand::CopyDraft { session }
            | DictationCommand::CopyOriginal { session } => {
                copy = Some(a.coordinator.text(&session, false)?);
            }
        }
        let snapshot = a.coordinator.snapshot();
        drop(a);
        // The pasteboard write waits on a subprocess, so it runs after the lock is released.
        if let Some(text) = copy {
            copy_text(&text)?;
        }
        self.publish(app);
        Ok(snapshot)
    }

    /// Starts a recording. The microphone opens on its own thread while the
    /// context (for a Command) is captured here; the authority is released for
    /// both and taken again to accept the result.
    fn start<'a>(
        &'a self,
        app: &tauri::AppHandle,
        mut a: MutexGuard<'a, Authority>,
        device_id: Option<String>,
        literal: bool,
        contextual: Option<contextual::ContextualStart>,
        mode_entry: Option<ModeEntry>,
    ) -> Result<MutexGuard<'a, Authority>, DictationFault> {
        let key_down = jargon_latency::begin_session();
        a = self.settle_for_start(app, a)?;
        let model = self.verified_speech_model()?;
        // A parked draft is replaced, never lost: it stays copyable from
        // the tray until the next one replaces it or it expires.
        let replaced = a.keep_superseded_draft();
        let key = a
            .coordinator
            .begin(uuid::Uuid::new_v4().to_string(), model.clone())?;
        if replaced {
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.set_last_transcript(true);
            }
        }
        let cancel = reset_for_new_session(&mut a, &key, literal, mode_entry)?;
        let worker = self.hold(&mut a);
        // Capture before publishing the panel, without holding authority
        // across AppKit's main-queue hop. Cancel may win during capture.
        drop(a);
        announce_session_mode(app, &key, contextual.is_some(), mode_entry);
        if replaced {
            // Never purge the broker while holding authority (see expire).
            self.insertion.purge();
        }
        // The focused app is recorded now, before the panel can appear and well
        // before the (slower) context capture below. A Command records only the
        // focused app's identity: its result is pasted at that app's cursor if it
        // is still frontmost when the result arrives. The external source is never
        // a reviewed-insertion target.
        let (target, focus) = if contextual.is_none() {
            (
                Some(self.insertion.capture_target()),
                self.insertion.focused_app(),
            )
        } else {
            (None, self.insertion.focused_app())
        };
        jargon_latency::record(jargon_latency::Span::StartPrepare, key_down);
        // Warm the selected rewriter's connection while the user speaks. A Dictate
        // session never rewrites, so it skips the network.
        self.prewarm_rewriter(app, literal, contextual.is_some(), mode_entry);
        self.open_microphone(
            app,
            worker,
            CaptureStart {
                key: key.clone(),
                cancel: cancel.clone(),
                device_id,
                literal,
                model,
                contextual: contextual.clone(),
                mode_entry,
                key_down,
            },
        );
        let contextual_label =
            self.capture_start_context(app, &key, &cancel, contextual.as_ref())?;
        let mut a = self.authority()?;
        if !a.coordinator.is_current(&key)
            || cancel.is_cancelled()
            || contextual.as_ref().is_some_and(|c| !c.current(app))
        {
            cancel.cancel();
            drop_start_context(&mut a);
            return Err(fault("cancelled", "Recording cancelled."));
        }
        a.output = target
            .map(insertion::OutputState::capture)
            .unwrap_or_default();
        a.output.focus = focus;
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.set_contextual_label(contextual_label, contextual.as_ref().map(|_| key.clone()));
        }
        Ok(a)
    }

    /// Waits out the previous session's cleanup so a press right after a cancel
    /// still starts; busy only if that work outlasts the bound.
    fn settle_for_start<'a>(
        &self,
        app: &tauri::AppHandle,
        mut a: MutexGuard<'a, Authority>,
    ) -> Result<MutexGuard<'a, Authority>, DictationFault> {
        // A press while the previous dictation is still being rewritten
        // supersedes that rewrite instead of reporting "busy": the
        // rewrite is cancelled (its worker then winds down within the
        // settle below) and its plain transcript is kept for "Copy last
        // transcript", like any parked draft a new recording replaces.
        let superseding = a.rewrite_in_flight();
        if a.supersede_rewrite() {
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.set_last_transcript(true);
            }
        }
        // A cancelled rewrite (a local model mid-inference, a CLI
        // subprocess) may take longer to wind down: it is already gone, so
        // wait for it rather than report "busy" after discarding it.
        let bound = if superseding {
            SUPERSEDE_SETTLE
        } else {
            SETTLE
        };
        a = self.settle(a, bound);
        if a.workers > 0 {
            return Err(fault(
                "busy",
                "Jargon is finishing a previous operation. Try again in a moment.",
            ));
        }
        Ok(a)
    }

    /// The selected speech model, refused before the microphone opens when it
    /// is missing or damaged: the take would be lost otherwise.
    fn verified_speech_model(&self) -> Result<String, DictationFault> {
        let status = self
            .speech
            .status()
            .map_err(|e| fault(e.code(), &e.to_string()))?;
        let model = status.selected_model_id.ok_or_else(|| {
            fault(
                "model_required",
                "Choose and download a speech model in Models first.",
            )
        })?;
        if !status
            .models
            .iter()
            .any(|m| m.id == model && m.installed && m.verified)
        {
            return Err(fault(
                "model_required",
                "The selected speech model is missing or damaged. Download it again in Models.",
            ));
        }
        Ok(model)
    }

    /// Opens the microphone on its own thread: freezes this session's mappings
    /// and recognition settings, asks for microphone access, then starts the
    /// recorder. Holds `worker` until the recording is live.
    fn open_microphone(&self, app: &tauri::AppHandle, worker: WorkerGuard, start: CaptureStart) {
        let rt = self.clone();
        let handle = app.clone();
        std::thread::spawn(move || {
            let capture_started = Instant::now();
            let result = rt.prepare_and_open(&handle, &start, capture_started);
            let mut stop_now = false;
            let mut listening = false;
            let CaptureStart { key, cancel, .. } = start;
            if let Some(mut auth) = rt.authority_after_open(&cancel) {
                if !cancel.is_cancelled() {
                    diagnostics::record(
                        &handle,
                        DiagnosticStage::Capture,
                        outcome(result.is_ok()),
                        diagnostics::elapsed(capture_started),
                    );
                    match result {
                        Ok(()) => {
                            listening = auth.coordinator.recording(&key);
                            // The key came up while the microphone was
                            // still starting: stop now that audio exists.
                            stop_now = auth.coordinator.take_deferred_stop(&key);
                        }
                        Err(e) => {
                            auth.coordinator.fail(&key, e);
                        }
                    }
                }
            }
            // No new recording may start until old arming cleanup finishes.
            if cancel.is_cancelled() {
                let _ = rt.recorder.cancel();
            }
            rt.publish(&handle);
            if stop_now {
                drop(worker);
                let _ = rt.dispatch(&handle, DictationCommand::Stop { session: key });
            } else if listening && !cancel.is_cancelled() {
                // Load while the user speaks, still counted as this
                // start's worker so purge and model maintenance wait for
                // it. A failure here is reported by recognition, which
                // loads again; the audio is kept.
                let _ = rt.load_speech(&cancel);
            }
        });
    }

    fn prepare_and_open(
        &self,
        handle: &tauri::AppHandle,
        start: &CaptureStart,
        capture_started: Instant,
    ) -> Result<(), DictationFault> {
        let CaptureStart {
            key,
            cancel,
            literal,
            ..
        } = start;
        let preferences = start_preferences(handle, start)?;
        if !literal
            && preferences.mode == jargon_vault::Mode::Jargon
            && !handle
                .try_state::<crate::shell::Shell>()
                .is_some_and(|shell| shell.status().jargon_available)
        {
            return Err(fault("rewrite_unavailable", REWRITE_UNAVAILABLE));
        }
        let settings = handle.state::<crate::settings::SettingsState>();
        let recognition_settings = settings
            .with_vault(|vault| {
                jargon_domain::recognition_controls::RecognitionRepository::load(vault)
            })
            .map_err(|e| fault("recognition_settings", &e))?;
        let frozen_recognition = jargon_domain::recognition_controls::freeze_recognition(
            &recognition_settings,
            &start.model,
            *literal,
        )
        .map_err(|e| fault("recognition_settings", &e))?;
        let options = ResolveOptions {
            use_mappings: preferences.mappings_enabled,
            literal: *literal,
            protected_ranges: vec![],
        };
        let frozen = if options.use_mappings && !literal {
            Some(frozen_mappings(&settings, &preferences)?)
        } else {
            None
        };
        {
            let mut auth = self.authority()?;
            if cancel.is_cancelled() || !auth.coordinator.is_current(key) {
                return Err(fault("cancelled", "Recording cancelled."));
            }
            auth.mappings = frozen.map(Arc::new);
            auth.mapping_options = options;
            auth.mapping_domain = preferences.mapping_domain.clone();
            auth.recognition = Some(frozen_recognition);
        }
        if start
            .contextual
            .as_ref()
            .is_some_and(|c| !c.current(handle))
        {
            return Err(fault(
                "cancelled",
                "Contextual recording cancelled by privacy reset.",
            ));
        }
        setup::request_microphone(cancel)?;
        if !self.authority()?.coordinator.loading(key) {
            return Err(fault("cancelled", "Recording cancelled."));
        }
        // The microphone opens before the speech model loads: a cold load
        // takes seconds, and words spoken during it would be lost. The recorder
        // buffers the whole take; recognition waits for the model (see
        // `recognize`).
        self.open_if_armed(key, cancel, start.device_id.clone(), || {
            self.publish(handle);
            jargon_latency::record(jargon_latency::Span::MicPrepare, capture_started);
        })?;
        jargon_latency::record(jargon_latency::Span::KeyDownToMicOpen, start.key_down);
        Ok(())
    }

    /// Starts the recorder only while this session is still arming. `before_open` runs
    /// between that check and the start.
    fn open_if_armed(
        &self,
        key: &DictationKey,
        cancel: &CancellationToken,
        device_id: Option<String>,
        before_open: impl FnOnce(),
    ) -> Result<(), DictationFault> {
        {
            let mut auth = self.authority()?;
            if cancel.is_cancelled() || !auth.coordinator.arming(key) {
                return Err(fault("cancelled", "Recording cancelled."));
            }
        }
        before_open();
        let opening = Instant::now();
        self.recorder
            .start(device_id)
            .map_err(|e| fault("microphone", &e.to_string()))?;
        jargon_latency::record(jargon_latency::Span::RecorderStart, opening);
        Ok(())
    }

    /// The authority once the microphone has opened. An unavailable authority cancels the
    /// take, so the recorder is stopped and no speech model is loaded for it.
    fn authority_after_open(
        &self,
        cancel: &CancellationToken,
    ) -> Option<std::sync::MutexGuard<'_, Authority>> {
        let authority = self.authority().ok();
        if authority.is_none() {
            cancel.cancel();
        }
        authority
    }

    /// The context capture (Accessibility, then a screenshot) runs here, beside
    /// the recording that the capture thread is opening, instead of in front of
    /// it, so the first words of a Command are not lost. The queue this runs on
    /// still orders a quick key-up after this Start, so nothing is recognised
    /// before the context exists. A failure ends the session.
    fn capture_start_context(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        cancel: &CancellationToken,
        contextual: Option<&contextual::ContextualStart>,
    ) -> Result<Option<String>, DictationFault> {
        let Some(start) = contextual else {
            return Ok(None);
        };
        let context_started = Instant::now();
        let label = match self.capture_contextual_session(app, key, start) {
            Ok(label) => label,
            Err(contextual::ContextFailure(failure)) => {
                // The microphone is already opening: end it with the session.
                cancel.cancel();
                let cleanup = if let Ok(mut auth) = self.authority() {
                    if auth.coordinator.is_current(key) {
                        drop_start_context(&mut auth);
                        auth.coordinator.fail(key, failure.clone());
                    }
                    Some(self.hold(&mut auth))
                } else {
                    None
                };
                let rt = self.clone();
                std::thread::spawn(move || {
                    let _worker = cleanup;
                    let _ = rt.recorder.cancel();
                });
                self.publish(app);
                return Err(failure);
            }
        };
        jargon_latency::record(jargon_latency::Span::ContextCapture, context_started);
        Ok(Some(label))
    }

    /// Stops a recording now, or defers or ignores a stop that is early or late:
    /// a stop never errors and never discards. See `request_stop`.
    fn stop(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        session: DictationKey,
    ) -> Result<(), DictationFault> {
        if a.coordinator.request_stop(&session)? != StopRequest::Now {
            return Ok(());
        }
        let released = jargon_latency::mark_release();
        let worker = self.hold(a);
        let cancel = a.cancellation.clone();
        let rt = self.clone();
        let handle = app.clone();
        std::thread::spawn(move || {
            let stopping = Instant::now();
            let stopped = rt.recorder.stop();
            jargon_latency::record(jargon_latency::Span::RecorderStop, stopping);
            let completed = match stopped {
                Ok(audio) => rt.recognize(
                    &handle,
                    session.clone(),
                    Arc::new(audio),
                    cancel,
                    Instant::now() + RETAINED_AUDIO,
                ),
                Err(e) => {
                    if let Ok(mut auth) = rt.authority() {
                        auth.coordinator
                            .fail(&session, fault("microphone", &e.to_string()));
                    }
                    None
                }
            };
            drop(worker);
            jargon_latency::record(jargon_latency::Span::ReleaseToAsrDone, released);
            rt.after_recognition(&handle, completed);
        });
        Ok(())
    }

    fn retry(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        session: &DictationKey,
    ) -> Result<(), DictationFault> {
        if a.workers > 0 {
            return Err(fault("busy", "The previous model operation is finishing."));
        }
        let retained = match a.retry.take() {
            Some(r) if &r.key == session && Instant::now() < r.expires => r,
            other => {
                a.retry = other;
                return Err(fault(
                    "retry_expired",
                    "This recording is no longer available. Start a new recording.",
                ));
            }
        };
        let next = match a.coordinator.retry(session) {
            Ok(next) => next,
            Err(error) => {
                a.retry = Some(retained);
                return Err(error);
            }
        };
        let cancel = CancellationToken::new();
        a.cancellation = cancel.clone();
        let worker = self.hold(a);
        let rt = self.clone();
        let handle = app.clone();
        std::thread::spawn(move || {
            let completed = rt.recognize(
                &handle,
                next.clone(),
                retained.audio,
                cancel,
                retained.expires,
            );
            drop(worker);
            rt.after_recognition(&handle, completed);
        });
        Ok(())
    }

    /// Delivers a recognised draft directly when the session allows it, else
    /// publishes it and starts its rewrite.
    fn after_recognition(&self, handle: &tauri::AppHandle, completed: Option<DictationKey>) {
        let completed = completed.filter(|key| !self.deliver_after_recognition(handle, key));
        self.publish(handle);
        if let Some(completed) = completed {
            self.compose_after_recognition(handle, &completed);
        }
    }

    /// Releases the recorder and the insertion broker off the caller's thread,
    /// counted as a worker so a new start waits for it.
    fn end_session(&self, a: &mut Authority) {
        end_session_state(a);
        let worker = self.hold(a);
        let rt = self.clone();
        std::thread::spawn(move || {
            let _worker = worker;
            rt.insertion.purge();
            let _ = rt.recorder.cancel();
        });
    }

    /// Recognises `audio` for `session` and applies the frozen mappings. Returns
    /// the session when its draft is ready.
    pub(super) fn recognize(
        &self,
        app: &tauri::AppHandle,
        session: DictationKey,
        audio: Arc<AudioBuffer>,
        cancel: CancellationToken,
        expires: Instant,
    ) -> Option<DictationKey> {
        if let Ok(mut a) = self.authority() {
            if cancel.is_cancelled() || !a.coordinator.is_current(&session) {
                return None;
            }
            a.audio_deadline = Some((session.clone(), expires));
        }
        let frozen = self.authority().ok().and_then(|a| a.recognition.clone());
        let model_started = Instant::now();
        let loaded = self.load_speech(&cancel);
        {
            let a = self.authority().ok()?;
            if a.coordinator.is_current(&session) && !cancel.is_cancelled() {
                diagnostics::record(
                    app,
                    DiagnosticStage::ModelLoad,
                    speech_outcome(&loaded),
                    diagnostics::elapsed(model_started),
                );
            }
        }
        let asr_ran = loaded.is_ok();
        let recognition_started = Instant::now();
        let result = loaded.and_then(|()| {
            let hints = frozen
                .as_ref()
                .ok_or(jargon_speech::SpeechError::StateUnavailable)?;
            self.speech.transcribe_with_hints(
                &audio.samples,
                audio.sample_rate,
                &cancel,
                hints.hints(),
            )
        });
        let asr_duration = diagnostics::elapsed(recognition_started);
        let resolver_started = Instant::now();
        let mapping_result = match &result {
            Ok(text) => self.resolve_mappings(text, &cancel),
            Err(_) => None,
        };
        jargon_latency::record(jargon_latency::Span::Resolve, resolver_started);
        let mut a = self.authority().ok()?;
        if cancel.is_cancelled() || !a.coordinator.is_current(&session) {
            return None;
        }
        a.audio_deadline = None;
        if asr_ran {
            diagnostics::record(
                app,
                DiagnosticStage::Asr,
                speech_outcome(&result),
                asr_duration,
            );
        }
        if let Some(resolved) = &mapping_result {
            diagnostics::record(
                app,
                DiagnosticStage::Resolver,
                outcome(resolved.is_ok()),
                diagnostics::elapsed(resolver_started),
            );
        }
        match result {
            Ok(text) => {
                accept_transcript(&mut a, &session, text, mapping_result);
                rebase_reply_context(&mut a, &session);
                a.retry = None;
            }
            Err(e) => {
                a.coordinator
                    .fail(&session, fault(e.code(), &e.to_string()));
                if Instant::now() < expires {
                    a.retry = Some(RetainedAudio {
                        key: session,
                        audio,
                        expires,
                    });
                    a.coordinator.set_retry_available(true);
                }
            }
        }
        if a.coordinator.snapshot().phase == DictationPhase::Ready {
            return a.coordinator.snapshot().session;
        }
        None
    }

    /// Matches the transcript against a code phrase first, then the session's
    /// frozen mappings. None when mappings are off for this session.
    fn resolve_mappings(
        &self,
        text: &str,
        cancel: &CancellationToken,
    ) -> Option<Result<ResolvedCapture, jargon_mappings::MappingError>> {
        let (library, options) = self
            .authority()
            .ok()
            .map(|a| (a.mappings.clone(), a.mapping_options.clone()))?;
        let library = library?;
        Some((|| {
            let phrase = library
                .match_captured_instruction_with_cancel(text, &options, || cancel.is_cancelled())?;
            if phrase.outcome != CodePhraseOutcome::Unchanged {
                Ok(ResolvedCapture::Phrase(phrase))
            } else {
                library
                    .resolve_with_cancel(text, &options, || cancel.is_cancelled())
                    .map(ResolvedCapture::Mapping)
            }
        })())
    }
}

/// Clears everything the previous session left and binds the new one. Returns
/// the new session's cancellation.
fn reset_for_new_session(
    a: &mut Authority,
    key: &DictationKey,
    literal: bool,
    mode_entry: Option<ModeEntry>,
) -> Result<CancellationToken, DictationFault> {
    a.image.clear();
    a.ocr.clear();
    a.reply.clear();
    let cancel = CancellationToken::new();
    a.cancellation = cancel.clone();
    a.retry = None;
    a.recognition = None;
    a.mappings = None;
    a.mapping_result = None;
    a.code_phrase = None;
    a.cleanup = None;
    a.mapping_options = ResolveOptions {
        literal,
        ..Default::default()
    };
    a.invalidate_screenshot();
    a.invalidate_reply();
    a.selection.clear();
    a.window.clear();
    a.invocation.revoke();
    a.preparation.clear();
    a.contextual.clear();
    a.entry.clear();
    a.entry.bind(key, mode_entry);
    a.coordinator.set_mode_entry(key, mode_entry)?;
    Ok(cancel)
}

/// The pill colors its bars by session mode. Tell it before the first snapshot
/// of this session is published, from what is known here: the contextual start,
/// the Plain/Prompt receipt, else the selected mode.
fn announce_session_mode(
    app: &tauri::AppHandle,
    key: &DictationKey,
    contextual: bool,
    mode_entry: Option<ModeEntry>,
) {
    if let Some(shell) = app.try_state::<crate::shell::Shell>() {
        let preferences = app
            .state::<crate::settings::SettingsState>()
            .snapshot()
            .map(|settings| settings.preferences)
            .unwrap_or_default();
        shell.set_session_mode(
            key.generation,
            crate::pill::session_mode(contextual, mode_entry, &preferences),
        );
    }
}

/// The preferences a new recording runs with: the saved ones, as the mode entry
/// and a contextual start override them.
fn start_preferences(
    handle: &tauri::AppHandle,
    start: &CaptureStart,
) -> Result<jargon_vault::Preferences, DictationFault> {
    let mut preferences = handle
        .state::<crate::settings::SettingsState>()
        .snapshot()
        .map_err(|e| fault("settings", &e))?
        .preferences;
    if let Some(entry) = start.mode_entry {
        entry.apply_preferences(&mut preferences);
    }
    if start.contextual.is_some() {
        preferences.mode = jargon_vault::Mode::Jargon;
        preferences.context_enabled = true;
    }
    Ok(preferences)
}

fn frozen_mappings(
    settings: &crate::settings::SettingsState,
    preferences: &jargon_vault::Preferences,
) -> Result<jargon_mappings::FrozenLibrary, DictationFault> {
    settings
        .with_vault(|vault| {
            MappingRepository::load(vault)
                .and_then(|library| library.freeze(preferences.mapping_domain.as_deref()))
                .map_err(|e| e.to_string())
        })
        .map_err(|e| {
            fault(
                "mapping_library",
                &format!("{e} Choose Literal to dictate without mappings."),
            )
        })
}

/// Completes the session's draft with the transcript as the mappings or a code
/// phrase left it.
fn accept_transcript(
    a: &mut Authority,
    session: &DictationKey,
    text: String,
    mapping_result: Option<Result<ResolvedCapture, jargon_mappings::MappingError>>,
) {
    match mapping_result {
        Some(Ok(ResolvedCapture::Phrase(phrase))) => {
            let summary = phrases::summary(&phrase);
            let accepted = a.coordinator.complete_exact_expansion(
                session,
                text,
                phrase.mapped_text.clone(),
                summary,
            );
            a.code_phrase = accepted.then_some(phrase);
            a.mapping_result = None;
        }
        Some(Ok(ResolvedCapture::Mapping(resolved))) => {
            let summary = mapping_summary(&resolved);
            let accepted =
                a.coordinator
                    .complete_mapped(session, text, resolved.mapped_text.clone(), summary);
            a.mapping_result = accepted.then_some(resolved);
        }
        Some(Err(error)) => {
            a.coordinator.complete_mapped(
                session,
                text.clone(),
                text,
                unmapped_summary(&error.to_string()),
            );
        }
        None => {
            a.coordinator.complete(session, text);
        }
    }
}

/// Recognition advances the draft's revision. A Command's captured context
/// follows it to the new key; anything that cannot follow is invalidated.
fn rebase_reply_context(a: &mut Authority, session: &DictationKey) {
    let Some(next) = a
        .coordinator
        .snapshot()
        .session
        .filter(|next| next != session)
    else {
        return;
    };
    if !a.contextual.active(session) {
        return;
    }
    if a.image.session.as_ref() == Some(session) && a.image.requested {
        // Recognition advances text identity, not image consent or freshness.
        // A Command's own screenshot is approved again, from the provider's
        // standing sharing, when the request is prepared.
        a.image.attachment = None;
        a.image.grant = None;
        if !a.image.auto {
            a.image.reply = None;
        }
        if a.image.broker.rebase(session, &next).is_err() {
            a.invalidate_screenshot();
        }
        a.image.session = Some(next.clone());
    }
    let _ = a.selection.state.rebase_for_reply(session, &next);
    let _ = a.window.state.rebase_for_reply(session, &next);
    if let Err(error) = a.reply.state.rebase_after_recognition(session, &next) {
        a.reply.state.fail(&next, error);
    }
}

fn edit_draft(
    app: &tauri::AppHandle,
    a: &mut Authority,
    session: &DictationKey,
    text: String,
) -> Result<(), DictationFault> {
    a.coordinator.edit(session, text)?;
    // An explicit edit takes the draft over from a hotkey rewrite.
    if a.composition.release_auto() {
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.delivered(crate::pill::Delivery::Review);
        }
    }
    // Editing cannot invoke a phrase and invalidates old offset ledgers.
    a.code_phrase = None;
    a.cleanup = None;
    a.output.invalidate_pending();
    a.composition.clear();
    if let Some(next) = a.coordinator.snapshot().session {
        a.reply.state.invalidate_for_edit(&next);
        a.selection.state.invalidate_for_edit(&next);
        a.window.state.invalidate_for_edit(&next);
        a.invocation.revoke();
        a.preparation.clear();
    }
    a.mapping_result = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn poisoned_runtime() -> (Runtime, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(root.path()).unwrap();
        let rt = Runtime::with_rewrite_root(
            path.join("speech"),
            path.join("rewriting"),
            Arc::new(crate::chatgpt::ChatgptState::default()),
        )
        .unwrap();
        rt.poison_authority();
        assert!(rt.authority().is_err());
        (rt, root)
    }
    fn key() -> DictationKey {
        DictationKey {
            session_id: "poisoned".into(),
            generation: 1,
            revision_id: 1,
        }
    }

    #[test]
    fn a_poisoned_authority_never_starts_the_recorder() {
        let (rt, _root) = poisoned_runtime();
        let mut reached = false;
        let result = rt.open_if_armed(&key(), &CancellationToken::new(), None, || {
            reached = true;
        });
        assert!(result.is_err());
        assert!(!reached, "the recorder start is never reached");
        assert_eq!(
            rt.recorder.snapshot().status,
            jargon_capture::CaptureStatus::Idle
        );
    }

    #[test]
    fn a_poisoned_authority_after_opening_cancels_the_take() {
        let (rt, _root) = poisoned_runtime();
        let cancel = CancellationToken::new();
        assert!(rt.authority_after_open(&cancel).is_none());
        assert!(
            cancel.is_cancelled(),
            "a cancelled take makes the capture thread cancel the recorder"
        );
    }
}
