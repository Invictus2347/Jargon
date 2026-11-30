//! The hotkey rewrite: how a dictation becomes a delivered rewrite, a parked request or the plain transcript.
use super::*;

/// A hotkey dictation in Rewrite mode: its result is delivered to the app the
/// user dictated in instead of waiting in Jargon for review.
#[derive(Clone)]
pub(in crate::runtime) struct AutoRewrite {
    pub(super) session_id: String,
    pub(super) generation: u32,
    /// App focused at the shortcut. Composition may reset the output state.
    pub(super) focus: Option<jargon_insertion::AppFocus>,
    /// Auto-send is off for the route: waiting in Jargon for the user's Send.
    pub(super) parked: bool,
    /// The user ticked "Always send" on that Send.
    pub(super) remember: bool,
    /// A Command result: never falls back to pasting the spoken instruction.
    pub(super) command: bool,
    /// An Auto Prompt (Services) session: its result goes back to the selection,
    /// and a failure inserts nothing (see `auto_prompt`).
    pub(in crate::runtime) auto_prompt: bool,
}
impl AutoRewrite {
    pub(in crate::runtime) fn owns(&self, key: &DictationKey) -> bool {
        self.owns_id(&key.session_id, key.generation)
    }
    pub(in crate::runtime) fn owns_id(&self, session_id: &str, generation: u32) -> bool {
        self.session_id == session_id && self.generation == generation
    }
}
/// Why a rewrite is being settled.
pub(in crate::runtime) enum Settle {
    /// A composition step finished (or was cancelled under it).
    Completed,
    /// Composition could not start.
    Failed,
    /// The deadline for this session id and generation passed.
    TimedOut(String, u32),
}
/// Longest a hotkey rewrite may hold the transcript before it is delivered as dictated.
pub(super) const REWRITE_DEADLINE: Duration = Duration::from_secs(45);
pub(super) const REWRITE_SKIPPED: &str = "rewrite skipped";
/// The selected rewriter has no connection to send through (no key loaded, not signed in).
pub(super) const NOT_CONNECTED: &str = "not connected";
/// The rewriter is connected but the user has not allowed it to receive text.
pub(super) const SHARING_OFF: &str = "sharing is off";

/// Why a transcript went out unrewritten, in the pill's few words. A rewriter
/// that is simply not ready says so instead of the generic "rewrite skipped".
pub(in crate::runtime) fn skipped_note(
    connection_ready: bool,
    consent_ready: bool,
) -> &'static str {
    if !connection_ready {
        NOT_CONNECTED
    } else if !consent_ready {
        SHARING_OFF
    } else {
        REWRITE_SKIPPED
    }
}

/// Why a rewrite that was sent produced nothing, in the pill's few words. The
/// transcript goes out as dictated either way; this says what happened.
pub(in crate::runtime) fn failure_note(code: Option<&str>) -> Option<&'static str> {
    match code? {
        "rate_limited" => Some("usage limit reached"),
        "timeout" => Some("too slow, sent as is"),
        "authentication" => Some("sign in again"),
        "provider_unavailable" | "connection_lost" => Some("provider unavailable"),
        _ => None,
    }
}

pub(super) const COMMAND_FAILED: &str = "Command failed. Open Jargon";

/// What a Command does when no usable result can be pasted. Its transcript is the
/// spoken instruction ("reply to this"), never text for the field.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::runtime) enum CommandFallback {
    /// Still composing past the deadline: the result lands in Jargon's review.
    Review,
    /// Composition failed, or the result needs a choice: show it in Jargon.
    Open,
}
/// The text a Command may paste, or why it goes to review instead. The request
/// text is the spoken instruction, so an "unchanged" result (or one that echoes
/// it) is never text for the field; neither is a result that rests on assumptions.
pub(in crate::runtime) fn command_text(
    final_text: Option<&str>,
    outcome: &str,
    instruction: &str,
    flags: &[String],
) -> Result<String, &'static str> {
    let text = final_text
        .filter(|t| !t.trim().is_empty())
        .ok_or("The command needs a choice.")?;
    if outcome == "unchanged" || text.trim() == instruction.trim() {
        return Err("The model returned the instruction, not a result.");
    }
    if flags.iter().any(|f| f == "assumptions_require_review") {
        return Err("The result rests on assumptions. Review it in Jargon.");
    }
    Ok(text.to_string())
}
pub(in crate::runtime) fn command_fallback(phase: Option<CompositionPhase>) -> CommandFallback {
    match phase {
        Some(CompositionPhase::Composing) => CommandFallback::Review,
        _ => CommandFallback::Open,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::runtime) enum RewriteStep {
    /// The session was cancelled or superseded: deliver nothing.
    Drop,
    /// Still composing, or the user is working with the parked request in Jargon.
    Wait,
    /// Prepared and the provider has auto-send on: send without the manual step.
    Send,
    /// Prepared but auto-send is off: keep it in Jargon for the user's Send.
    Park,
    /// Deliver the rewritten text.
    Rewritten,
    /// No usable rewrite: deliver the transcript, exactly as Dictate would.
    Transcript,
}
/// The next step for a hotkey rewrite. `live` means its session is still the
/// current Ready one; `gave_up` means composition could not start or timed out.
pub(in crate::runtime) fn rewrite_step(
    live: bool,
    gave_up: bool,
    phase: Option<CompositionPhase>,
    parked: bool,
    auto_send: bool,
) -> RewriteStep {
    if !live {
        return RewriteStep::Drop;
    }
    if parked {
        // The user is in Jargon with this request: only a result moves it on.
        return match phase {
            Some(CompositionPhase::Review) => RewriteStep::Rewritten,
            _ => RewriteStep::Wait,
        };
    }
    if gave_up {
        return RewriteStep::Transcript;
    }
    match phase {
        Some(CompositionPhase::Composing) => RewriteStep::Wait,
        Some(CompositionPhase::AwaitingSend) if auto_send => RewriteStep::Send,
        Some(CompositionPhase::AwaitingSend) => RewriteStep::Park,
        Some(CompositionPhase::Review) => RewriteStep::Rewritten,
        Some(CompositionPhase::Failed | CompositionPhase::Cancelled) | None => {
            RewriteStep::Transcript
        }
    }
}
/// A hotkey rewrite's next step, decided under the authority.
pub(super) struct SettledRewrite {
    pub(super) step: RewriteStep,
    pub(super) key: DictationKey,
    pub(super) preview_id: Option<String>,
    pub(super) note: Option<&'static str>,
    pub(super) remember: bool,
    pub(super) auto_prompt: bool,
    pub(super) rewrote: bool,
    pub(super) screenshot: bool,
}

/// How a hotkey rewrite that reached its end leaves the session.
pub(super) enum Finished {
    /// Delivered: the draft's key afterwards, whether it was rewritten, and the
    /// pill's note.
    Deliver {
        key: DictationKey,
        rewrote: bool,
        note: Option<&'static str>,
    },
    /// A Command without a usable result, kept in Jargon for review.
    KeptForReview(Option<CompositionPhase>),
}

impl Runtime {
    /// Rewrite mode took a hotkey dictation: the pill shows work in progress and
    /// the transcript is delivered as dictated if no rewrite arrives in time.
    pub(in crate::runtime) fn begin_auto_rewrite(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        command: bool,
    ) {
        if let Ok(mut a) = self.authority() {
            a.composition.auto = Some(AutoRewrite {
                session_id: key.session_id.clone(),
                generation: key.generation,
                focus: a.output.focus,
                parked: false,
                remember: false,
                command,
                auto_prompt: false,
            });
        }
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.delivered(crate::pill::Delivery::Rewriting);
        }
        let rt = self.clone();
        let handle = app.clone();
        let owner = (key.session_id.clone(), key.generation);
        std::thread::spawn(move || {
            std::thread::sleep(REWRITE_DEADLINE);
            rt.settle_rewrite_now(&handle, Settle::TimedOut(owner.0, owner.1));
        });
    }
    /// Delivery blocks on the pasteboard and the webview: never on an async worker.
    pub(in crate::runtime) fn settle_rewrite(&self, app: &tauri::AppHandle, cause: Settle) {
        let rt = self.clone();
        let handle = app.clone();
        std::thread::spawn(move || rt.settle_rewrite_now(&handle, cause));
    }
    /// Moves a hotkey rewrite to its next step. Every composition task calls this
    /// when it ends, so the session always ends delivered or explicitly parked.
    pub(super) fn settle_rewrite_now(&self, app: &tauri::AppHandle, cause: Settle) {
        let Ok(settings) = app.state::<crate::settings::SettingsState>().snapshot() else {
            return;
        };
        let mut flags = settings.preferences.auto_send;
        let auto_send = self.auto_send_flag(&mut flags).is_some_and(|flag| *flag);
        if let Some(settled) = self.advance_rewrite(app, &cause, settings.revision, auto_send) {
            self.carry_out_rewrite(app, settled);
        }
    }
    /// Advances the hotkey rewrite under the authority. A dropped rewrite (and its
    /// Auto Prompt) and a Command kept for review are ended and published here.
    /// Returns what is left to deliver, send or park; None when there is nothing
    /// to do now: no rewrite, a stale timeout, or a still-running rewrite.
    pub(super) fn advance_rewrite(
        &self,
        app: &tauri::AppHandle,
        cause: &Settle,
        settings_revision: u64,
        auto_send: bool,
    ) -> Option<SettledRewrite> {
        let mut a = self.authority().ok()?;
        let auto = a.composition.auto.clone()?;
        if let Settle::TimedOut(session_id, generation) = cause {
            if *session_id != auto.session_id || *generation != auto.generation {
                return None;
            }
        }
        let snapshot = a.coordinator.snapshot();
        let key = snapshot
            .session
            .filter(|key| auto.owns(key) && snapshot.phase == DictationPhase::Ready);
        let view = key
            .as_ref()
            .and_then(|key| a.composition.view.as_ref().filter(|v| &v.session == key));
        let step = rewrite_step(
            key.is_some(),
            !matches!(cause, Settle::Completed),
            view.map(|v| v.phase),
            auto.parked,
            auto_send,
        );
        let preview_id = view
            .and_then(|v| v.remote_preview.as_ref())
            .map(|preview| preview.preview_id.clone());
        let Some(key) = key else {
            a.composition.auto = None;
            drop(a);
            if auto.auto_prompt {
                self.drop_auto_prompt(None);
            }
            return None;
        };
        let screenshot = a.composition.sent_screenshot(&key);
        let (key, rewrote, mut note) = match step {
            RewriteStep::Drop => {
                a.composition.auto = None;
                drop(a);
                if auto.auto_prompt {
                    self.drop_auto_prompt(Some(&key));
                }
                return None;
            }
            RewriteStep::Wait => return None,
            RewriteStep::Send => (key, false, None),
            RewriteStep::Park => {
                if let Some(auto) = a.composition.auto.as_mut() {
                    auto.parked = true;
                }
                (key, false, None)
            }
            RewriteStep::Rewritten | RewriteStep::Transcript => {
                match self.finish_rewrite(
                    &mut a,
                    &auto,
                    key,
                    step == RewriteStep::Rewritten,
                    settings_revision,
                ) {
                    Finished::Deliver { key, rewrote, note } => (key, rewrote, note),
                    Finished::KeptForReview(phase) => {
                        drop(a);
                        self.publish(app);
                        self.command_not_inserted(app, command_fallback(phase));
                        return None;
                    }
                }
            }
        };
        if auto.auto_prompt && !rewrote && matches!(cause, Settle::TimedOut(..)) {
            note = Some("timed out");
        }
        Some(SettledRewrite {
            step,
            key,
            preview_id,
            note,
            remember: auto.remember,
            auto_prompt: auto.auto_prompt,
            rewrote,
            screenshot,
        })
    }
    /// Ends a rewrite that has its result, or none: adopts the rewrite, or notes
    /// for the pill why the transcript goes out as dictated.
    pub(super) fn finish_rewrite(
        &self,
        a: &mut Authority,
        auto: &AutoRewrite,
        key: DictationKey,
        has_result: bool,
        settings_revision: u64,
    ) -> Finished {
        a.composition.auto = None;
        let adopted = if has_result {
            self.adopt_rewrite(a, &key, settings_revision, auto.command)
        } else {
            Err("No rewrite.".into())
        };
        if auto.command && adopted.is_err() {
            // Keep the session and its composition for review in Jargon,
            // no longer promising a paste.
            let phase = a
                .composition
                .view
                .as_mut()
                .filter(|v| v.session == key)
                .map(|v| {
                    v.auto_deliver = false;
                    v.phase
                });
            return Finished::KeptForReview(phase);
        }
        let finished = match adopted {
            Ok((next, flagged)) => Finished::Deliver {
                key: next,
                rewrote: true,
                note: flagged.then_some("check changes"),
            },
            Err(_) => {
                // A request that was sent and failed says why; clear()
                // drops the failure, so read it first.
                let failed = failure_note(
                    a.composition
                        .view
                        .as_ref()
                        .filter(|v| v.session == key)
                        .and_then(|v| v.remote_error.as_ref())
                        .map(|e| e.code.as_str()),
                );
                a.composition.clear();
                // Only an account-backed route has a key or sign-in that
                // can be missing; local routes keep the generic note.
                let account_route = self.is_direct()
                    || self.is_router()
                    || self.is_anthropic()
                    || self.is_chatgpt();
                let note = failed.unwrap_or_else(|| {
                    skipped_note(
                        !account_route || self.rewrite_connection().is_ok(),
                        !account_route || self.rewrite_consent_revision().is_ok(),
                    )
                });
                Finished::Deliver {
                    key,
                    rewrote: false,
                    note: Some(note),
                }
            }
        };
        a.output.focus = auto.focus;
        finished
    }
    pub(super) fn carry_out_rewrite(&self, app: &tauri::AppHandle, settled: SettledRewrite) {
        let SettledRewrite {
            step,
            key,
            preview_id,
            note,
            remember,
            auto_prompt,
            rewrote,
            screenshot,
        } = settled;
        match step {
            RewriteStep::Park if auto_prompt => self.park_auto_prompt(app, &key),
            RewriteStep::Park => {
                if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                    shell.delivered(crate::pill::Delivery::AwaitingSend);
                }
            }
            RewriteStep::Send => {
                let sent = preview_id
                    .ok_or_else(|| "This preview expired.".to_string())
                    .and_then(|id| self.send_remote(app, key, id));
                if sent.is_err() {
                    self.settle_rewrite_now(app, Settle::Failed);
                }
            }
            _ => {
                self.publish(app);
                if auto_prompt {
                    self.settle_auto_prompt(app, &key, rewrote, note);
                } else {
                    self.deliver_draft(app, &key, note, screenshot);
                }
                if remember {
                    self.remember_auto_send(app);
                }
            }
        }
    }
    /// A Command result could not be pasted. Nothing is delivered: the session and
    /// its composition stay in Jargon, and a failure brings Jargon forward.
    pub(super) fn command_not_inserted(&self, app: &tauri::AppHandle, fallback: CommandFallback) {
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.delivered(match fallback {
                CommandFallback::Review => crate::pill::Delivery::Review,
                CommandFallback::Open => crate::pill::Delivery::Failed(COMMAND_FAILED),
            });
        }
        if fallback == CommandFallback::Open {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let _ = crate::shell::open_settings(handle);
            });
        }
    }
    /// The reviewed-result checks of `use_composition`, minus the manual
    /// acknowledgement: flagged changes are delivered with a pill caveat.
    /// A Command result is a text-source reply task by construction; it is adopted
    /// for pasting. Every other reply draft stays Copy only.
    pub(super) fn adopt_rewrite(
        &self,
        a: &mut Authority,
        key: &DictationKey,
        settings_revision: u64,
        command: bool,
    ) -> Result<(DictationKey, bool), String> {
        let connection = self.rewrite_connection()?;
        let consent = self.rewrite_consent_revision()?;
        // A screenshot-only Command is a reply task by construction too: its request carries
        // the spoken stance instead of a text source.
        let reply = a
            .composition
            .request
            .as_ref()
            .is_some_and(|r| r.request.reply_task.is_some())
            || (command
                && a.contextual.composes_image_only(key)
                && a.composition
                    .request
                    .as_ref()
                    .is_some_and(|r| r.identity.schema_version == 2));
        if reply && !(command && a.contextual.inserts(key)) {
            return Err("Reply drafts are Copy only.".into());
        }
        let view = a
            .composition
            .view
            .as_ref()
            .filter(|v| {
                &v.session == key && (reply || !v.input.as_ref().is_some_and(|i| i.copy_only))
            })
            .ok_or("This result expired.")?;
        let review = view.review.as_ref().ok_or("This result expired.")?;
        validate_review_authority(review, &connection, settings_revision, consent)?;
        if reply {
            // Diff-based flags compare against the spoken instruction, so they say
            // nothing about a Command result; its own checks are in `command_text`.
            let instruction = a
                .composition
                .request
                .as_ref()
                .map(|r| r.request.text.as_str())
                .unwrap_or_default();
            let text = command_text(
                review.final_text.as_deref(),
                &review.receipt.outcome,
                instruction,
                &review.receipt.material_flags,
            )?;
            return Ok((adopt_composed(a, key, text)?, false));
        }
        let text = review
            .final_text
            .clone()
            .filter(|text| !text.trim().is_empty())
            .ok_or("The rewrite needs a choice.")?;
        let flagged = !review.receipt.material_flags.is_empty();
        Ok((adopt_composed(a, key, text)?, flagged))
    }
    /// The selected remote route's auto-send opt-in. Local routes have none.
    pub(super) fn auto_send_flag<'a>(
        &self,
        flags: &'a mut jargon_vault::AutoSend,
    ) -> Option<&'a mut bool> {
        if self.is_router() {
            Some(&mut flags.openrouter)
        } else if self.is_anthropic() {
            Some(&mut flags.anthropic)
        } else if self.is_chatgpt() {
            Some(&mut flags.chatgpt)
        } else if let Some(provider) = self.cli_provider() {
            // Each installed CLI has its own saved hotkey opt-in.
            use crate::local_cli::Provider as Cli;
            Some(match provider {
                Cli::Claude => &mut flags.claude_code,
                Cli::Codex => &mut flags.codex,
                Cli::Grok => &mut flags.grok,
                Cli::Antigravity => &mut flags.antigravity,
                Cli::Gemini => &mut flags.gemini,
                Cli::Cursor => &mut flags.cursor,
                Cli::OpenCode => &mut flags.opencode,
                Cli::Copilot => &mut flags.copilot,
                Cli::Qwen => &mut flags.qwen,
                Cli::Kimi => &mut flags.kimi,
            })
        } else if self.is_direct() {
            Some(&mut flags.openai)
        } else {
            None
        }
    }
    /// "Always send" ticked on a Send: persisted once that session has ended, so
    /// the settings change cannot invalidate the request it was given with.
    pub(super) fn remember_auto_send(&self, app: &tauri::AppHandle) {
        let settings = app.state::<crate::settings::SettingsState>();
        let Ok(previous) = settings.snapshot() else {
            return;
        };
        let mut next = previous.preferences;
        match self.auto_send_flag(&mut next.auto_send) {
            Some(flag) if !*flag => *flag = true,
            _ => return,
        }
        if let Ok(snapshot) = settings.save_configured(app, previous.revision, next) {
            let _ = app.emit("settings-changed-v1", snapshot);
        }
    }
    pub(in crate::runtime) fn compose_after_recognition(
        &self,
        app: &tauri::AppHandle,
        completed_key: &DictationKey,
    ) {
        if !self.start_compose_after_recognition(app, completed_key) {
            // A Command that will not compose (expired source, Literal, code phrase)
            // must not fail silently while the user is in another app.
            let stranded = self.authority().is_ok_and(|a| {
                a.contextual.inserts(completed_key)
                    && !a
                        .composition
                        .auto
                        .as_ref()
                        .is_some_and(|x| x.owns(completed_key))
            });
            if stranded {
                self.command_not_inserted(app, CommandFallback::Open);
            }
            // No-op unless a hotkey rewrite owns this session: then it must not strand.
            self.settle_rewrite(app, Settle::Failed);
        }
    }
    /// True when a composition task was started.
    pub(super) fn start_compose_after_recognition(
        &self,
        app: &tauri::AppHandle,
        completed_key: &DictationKey,
    ) -> bool {
        let Ok(mut settings) = app.state::<crate::settings::SettingsState>().snapshot() else {
            return false;
        };
        if let Ok(a) = self.authority() {
            settings.preferences = a.session_preferences(completed_key, &settings.preferences);
        }
        if settings.preferences.mode != jargon_vault::Mode::Jargon {
            return false;
        }
        let command;
        let key = {
            let Ok(mut a) = self.authority() else {
                return false;
            };
            // A screenshot session waits for image review; a readable-text session
            // composes now with the spoken instruction as the user's response.
            // A Command with no readable text has no reply source to accept: its window
            // screenshot and the spoken instruction are everything.
            if a.contextual.active(completed_key)
                && !(a.contextual.composes_after_dictation(completed_key)
                    && (a.reply.state.accept_spoken(completed_key)
                        || (a.contextual.composes_image_only(completed_key)
                            && a.image.requested_for(completed_key))))
            {
                return false;
            }
            if !a.coordinator.is_current(completed_key)
                || a.mapping_options.literal
                || a.code_phrase.is_some()
                || a.coordinator.snapshot().phase != DictationPhase::Ready
            {
                return false;
            }
            command = a.contextual.inserts(completed_key);
            a.coordinator.snapshot().session
        };
        let started = key.is_some();
        if let (Some(key), true) = (key.as_ref(), command) {
            // Owned before composition starts, so the view is marked auto-delivered.
            self.begin_auto_rewrite(app, key, true);
        }
        if let Some(key) = key {
            let rt = self.clone();
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let owner = key.clone();
                let result = async {
                    let loading = rt.prepare_rewriter(&handle, &key).await?;
                    rt.begin_composition(
                        &handle,
                        key,
                        Start::New {
                            options: ComposeOptions::from(&settings.preferences),
                            rewrite_phrase: false,
                        },
                        loading,
                    )
                }
                .await;
                if let Err(error) = result {
                    // A rewrite superseded by a new recording ends quietly: its
                    // error belongs to a session that is no longer current.
                    if rt
                        .authority()
                        .is_ok_and(|a| a.coordinator.is_current(&owner))
                    {
                        rt.report_error(&handle, &error);
                    }
                    rt.settle_rewrite(&handle, Settle::Failed);
                }
            });
        }
        started
    }
}
