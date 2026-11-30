//! Native model connection and revision-bound composition orchestration.
use super::*;
use jargon_compose::{ComposeRequestV1, NoCapabilities};
use jargon_domain::composition_contract::{
    CompositionCommand as ComposeCommand, CompositionPhase, CompositionView, LocalProtocol,
    ReviewData,
};
use jargon_domain::composition_guards::{
    accepts_completion, needs_mapping_rebase, validate_review_authority,
};
use jargon_domain::composition_request::{build_request, ComposeOptions};
use jargon_domain::json_payload::encode;
use jargon_domain::model_capabilities::FrozenFeaturePermit;
use jargon_local_endpoint::{
    CancellationToken as ComposeCancel, ConnectionProfile, EndpointSnapshot, LocalPreparation,
};
use jargon_vault::{DocumentChange, DocumentKind};

mod auto_rewrite;
mod local_route;
#[cfg(test)]
pub(super) use local_route::LOCAL_PROFILE;
mod remote_send;
mod request;
pub(super) use auto_rewrite::*;
use local_route::*;
use request::*;

#[derive(Default)]
pub(super) struct CompositionState {
    pub(super) view: Option<CompositionView>,
    request: Option<ComposeRequestV1>,
    settings_revision: u64,
    dispatch_started: bool,
    feature_permit: Option<jargon_domain::model_capabilities::FrozenFeaturePermit>,
    pending_remote:
        Option<jargon_domain::composition_guards::PendingSend<super::remote::PreparedRemote>>,
    pub(super) cancel: Option<ComposeCancel>,
    /// Survives `clear`: a rewrite restarts composition without losing its owner.
    pub(super) auto: Option<AutoRewrite>,
}
/// The review's error line for a failed provider request: the route's own
/// words when it kept them, else the generic line.
pub(super) fn provider_failure_message(detail: Option<String>) -> String {
    match detail {
        Some(detail) => format!("{detail} Your Original remains available."),
        None => "The provider request failed. Your Original remains available.".into(),
    }
}
impl CompositionState {
    /// The prepared outbound request for this session carries a window screenshot.
    fn request_screenshot(&self, key: &DictationKey) -> bool {
        self.view
            .as_ref()
            .filter(|v| &v.session == key)
            .and_then(|v| v.input.as_ref())
            .is_some_and(|input| input.screenshot)
    }
    /// That request was dispatched, so a delivered result says a screenshot was sent with it,
    /// whatever text is delivered.
    fn sent_screenshot(&self, key: &DictationKey) -> bool {
        self.dispatch_started && self.request_screenshot(key)
    }
    /// The user took over in Jargon. True when the pill was still showing the rewrite.
    pub(super) fn release_auto(&mut self) -> bool {
        self.auto.take().is_some_and(|auto| !auto.parked)
    }
    fn may_have_dispatched(&self) -> bool {
        self.dispatch_started
            && self
                .view
                .as_ref()
                .is_some_and(|v| matches!(v.phase, CompositionPhase::Composing))
    }
    pub(super) fn clear(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        self.pending_remote = None;
        self.dispatch_started = false;
        self.feature_permit = None;
        // Keep a terminal sequence tombstone for this revision. Maintenance can
        // clear composition without changing the dictation key; restarting at
        // sequence zero would be rejected by the renderer's stale-event guard.
        if let Some(view) = self.view.as_mut() {
            view.sequence = view.sequence.saturating_add(1);
            view.phase = CompositionPhase::Cancelled;
            view.review = None;
            view.error = None;
            view.input = None;
            view.remote_preview = None;
            view.remote_error = None;
        }
        self.request = None;
    }
}
impl Runtime {
    pub(super) fn publish_composition(&self, app: &tauri::AppHandle) {
        if let Ok(a) = self.authority() {
            if let Some(view) = &a.composition.view {
                let _ = app.emit_to("main", "composition-status-v1", view);
            }
        }
    }
    fn composition_view(&self, key: &DictationKey) -> Result<Option<CompositionView>, String> {
        let a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        Ok(a.composition
            .view
            .as_ref()
            .filter(|v| &v.session == key)
            .cloned())
    }
    pub(crate) fn invalidate_composition(&self, app: &tauri::AppHandle) {
        if let Ok(mut a) = self.authority() {
            a.invocation.revoke();
            a.composition.clear();
        }
        self.publish_composition(app);
    }
    fn revalidate_context(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
    ) -> Result<(), String> {
        let original = a
            .composition
            .request
            .clone()
            .ok_or("Composition context expired.")?;
        let mut fresh = original.clone();
        let cancel = a
            .composition
            .cancel
            .clone()
            .ok_or("Composition was cancelled.")?;
        self.attach_selection(app, a, key, &mut fresh, &cancel)?;
        self.attach_window(app, a, key, &mut fresh, &cancel)?;
        self.attach_ocr(app, a, key, &mut fresh, &cancel)?;
        self.attach_reply(app, a, key, &mut fresh, &cancel)?;
        if original.identity.schema_version == 2 {
            self.validate_screenshot(app, a, key)?;
        }
        let normalize = |mut values: Vec<jargon_compose::Evidence>| {
            for value in &mut values {
                value.age_ms = 0;
            }
            serde_json::to_value(values).ok()
        };
        if normalize(original.evidence) != normalize(fresh.evidence)
            || serde_json::to_value(original.request.reply_task).ok()
                != serde_json::to_value(fresh.request.reply_task).ok()
        {
            return Err("The reviewed context changed. Refresh and review a new request.".into());
        }
        if cancel.is_cancelled() {
            return Err("The context expired or was cancelled.".into());
        }
        Ok(())
    }
    fn validate_composition_feature(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> Result<(), String> {
        let mut a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        self.revalidate_context(app, &mut a, key)?;
        let permit = a
            .composition
            .feature_permit
            .as_ref()
            .ok_or("Model capability approval expired.")?;
        self.validate_model_feature(app, &a, permit)
    }
    fn use_composition(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        attempt: String,
        acknowledged: bool,
        copy: bool,
    ) -> Result<DictationSnapshot, String> {
        let _reservation = self.reserve_maintenance()?;
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let connection = self.rewrite_connection()?;
        let mut a = self.authority()?;
        a.coordinator.text(&key, false).map_err(|e| e.message)?;
        if !copy
            && (a
                .composition
                .request
                .as_ref()
                .is_some_and(|r| r.request.reply_task.is_some())
                || a.composition
                    .view
                    .as_ref()
                    .and_then(|v| v.input.as_ref())
                    .is_some_and(|i| i.copy_only))
        {
            return Err(
                "Reply drafts are Copy only. Review the response and copy it explicitly.".into(),
            );
        }
        let review = a
            .composition
            .view
            .as_ref()
            .filter(|v| v.session == key)
            .and_then(|v| v.review.as_ref())
            .ok_or("This result expired.")?;
        validate_review_authority(
            review,
            &connection,
            settings.revision,
            self.rewrite_consent_revision()?,
        )?;
        if review.receipt.identity.attempt_id != attempt {
            return Err("This result was replaced by a newer attempt.".into());
        }
        if !review.receipt.material_flags.is_empty() && !acknowledged {
            return Err(
                "Review and acknowledge the flagged changes before using this result.".into(),
            );
        }
        let text = review
            .final_text
            .clone()
            .ok_or("Choose a clarification or keep Original first.")?;
        if copy {
            copy_text(&text).map_err(|e| e.message)?;
        } else {
            adopt_composed(&mut a, &key, text)?;
        }
        let snapshot = a.coordinator.snapshot();
        drop(a);
        self.publish(app);
        Ok(snapshot)
    }
}
/// Makes a validated composition result the Draft. Original is untouched.
fn adopt_composed(
    a: &mut Authority,
    key: &DictationKey,
    text: String,
) -> Result<DictationKey, String> {
    // From the prepared outbound request, not from what was captured.
    let screenshot = a.composition.request_screenshot(key);
    a.coordinator
        .apply_composed(key, text, screenshot)
        .map_err(|e| e.message)?;
    let next = a
        .coordinator
        .snapshot()
        .session
        .ok_or("This draft expired.")?;
    a.reply.state.invalidate_for_edit(&next);
    a.selection.state.invalidate_for_edit(&next);
    a.window.state.invalidate_for_edit(&next);
    a.invocation.revoke();
    a.preparation.clear();
    a.cleanup = None;
    a.output.invalidate_pending();
    a.mapping_result = None;
    a.code_phrase = None;
    if let Some(view) = a.composition.view.as_mut() {
        view.session = next.clone();
        view.sequence = view.sequence.saturating_add(1);
    }
    Ok(next)
}
/// Any explicit review action means the user took over from the hotkey rewrite.
fn takes_over_review(command: &ComposeCommand) -> bool {
    !matches!(
        command,
        ComposeCommand::Connection {}
            | ComposeCommand::Connect { .. }
            | ComposeCommand::DiscoverLocal { .. }
            | ComposeCommand::StartLocalRuntime { .. }
            | ComposeCommand::TestLocal {}
            | ComposeCommand::Disconnect {}
            | ComposeCommand::Get { .. }
            | ComposeCommand::Send { .. }
    )
}

#[tauri::command]
pub(crate) async fn composition_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: ComposeCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        8192,
        "Composition request is too large.",
        "Unsupported composition request.",
    )?;
    let rt = app.state::<Runtime>();
    let settings = app.state::<crate::settings::SettingsState>();
    if takes_over_review(&command)
        && rt
            .authority()
            .is_ok_and(|mut a| a.composition.release_auto())
    {
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.delivered(crate::pill::Delivery::Review);
        }
    }
    match command {
        ComposeCommand::Connection {} => encode(
            connection_view(&rt, &settings)?,
            "Could not encode connection.",
        ),
        ComposeCommand::DiscoverLocal { origin } => {
            super::local_runtimes::discover(rt.local_endpoint.clone(), origin).await
        }
        ComposeCommand::StartLocalRuntime { runtime } => {
            super::local_runtimes::start(runtime).await?;
            Ok(serde_json::json!({ "started": true }))
        }
        ComposeCommand::TestLocal {} => {
            let report = rt
                .local_endpoint
                .test_connection(ComposeCancel::new())
                .await;
            encode(report, "Could not encode the test.")
        }
        ComposeCommand::Connect {
            origin,
            model,
            output_tokens,
            consent,
            protocol,
        } => {
            if !consent {
                return Err("Allow this local route before connecting.".into());
            }
            let profile = ConnectionProfile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: 1,
                origin,
                model,
                output_tokens,
                route_consent_reference: uuid::Uuid::new_v4().to_string(),
                protocol: match protocol {
                    LocalProtocol::LlamaCpp => jargon_local_endpoint::Protocol::LlamaCpp,
                    LocalProtocol::Openai => jargon_local_endpoint::Protocol::OpenAi,
                },
            };
            encode(
                connect_local(&app, profile).await?,
                "Could not encode connection.",
            )
        }
        ComposeCommand::Disconnect {} => {
            encode(disconnect_local(&app)?, "Could not encode connection.")
        }
        ComposeCommand::Get { session } => encode(
            rt.composition_view(&session)?,
            "Could not encode composition.",
        ),
        ComposeCommand::Compose {
            session,
            options,
            rewrite_expanded_prompt,
        } => {
            let loading = rt.prepare_rewriter(&app, &session).await?;
            let view = rt.begin_composition(
                &app,
                session,
                Start::New {
                    options,
                    rewrite_phrase: rewrite_expanded_prompt,
                },
                loading,
            )?;
            encode(view, "Could not encode composition.")
        }
        ComposeCommand::Send {
            session,
            preview_id,
            always_send,
        } => {
            if always_send {
                if let Ok(mut a) = rt.authority() {
                    if let Some(auto) = a.composition.auto.as_mut().filter(|x| x.owns(&session)) {
                        auto.remember = true;
                    }
                }
            }
            encode(
                rt.send_remote(&app, session, preview_id)?,
                "Could not encode composition.",
            )
        }
        ComposeCommand::Retry { session } => {
            let loading = rt.prepare_rewriter(&app, &session).await?;
            let view = rt.begin_composition(&app, session, Start::Retry, loading)?;
            encode(view, "Could not encode composition.")
        }
        ComposeCommand::Cancel { session } => encode(
            cancel_composition(&app, &session)?,
            "Could not encode composition.",
        ),
        ComposeCommand::UseResult {
            session,
            attempt_id,
            acknowledged,
        } => encode(
            rt.use_composition(&app, session, attempt_id, acknowledged, false)?,
            "Could not encode draft.",
        ),
        ComposeCommand::CopyResult {
            session,
            attempt_id,
            acknowledged,
        } => encode(
            rt.use_composition(&app, session, attempt_id, acknowledged, true)?,
            "Could not encode draft.",
        ),
        ComposeCommand::KeepOriginal { session } => {
            encode(keep_original(&app, session)?, "Could not encode Original.")
        }
        ComposeCommand::Choose { session, choice_id } => {
            if !choice_id.ends_with(":keep") {
                let view = rt.begin_composition(&app, session, Start::Choose(choice_id), None)?;
                return encode(view, "Could not encode clarification.");
            }
            encode(
                keep_wording(&app, &session, &choice_id)?,
                "Could not encode preserved wording.",
            )
        }
    }
}

fn cancel_composition(
    app: &tauri::AppHandle,
    session: &DictationKey,
) -> Result<Option<CompositionView>, String> {
    let rt = app.state::<Runtime>();
    {
        let mut a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
        a.invalidate_screenshot();
        a.invalidate_reply();
        a.selection.clear();
        a.window.clear();
        a.invocation.revoke();
        a.preparation.clear();
        a.composition.pending_remote = None;
        if let Some(cancel) = a.composition.cancel.take() {
            cancel.cancel();
        }
        let may_have_sent = a.composition.may_have_dispatched();
        if let Some(view) = a.composition.view.as_mut() {
            view.sequence = view.sequence.saturating_add(1);
            view.phase = CompositionPhase::Cancelled;
            view.review = None;
            view.error = None;
            view.remote_preview = None;
            view.remote_error = may_have_sent.then(|| {
                jargon_direct_api::Error {
                    code: jargon_direct_api::ErrorCode::Cancelled,
                    request_may_have_been_received: true,
                    usage_may_have_been_charged: true,
                }
                .into()
            });
        }
    }
    rt.publish_composition(app);
    rt.publish_context::<jargon_insertion::selection_context::SelectionKind>(app);
    rt.publish_context::<jargon_insertion::window_context::WindowKind>(app);
    rt.composition_view(session)
}

fn keep_original(
    app: &tauri::AppHandle,
    session: DictationKey,
) -> Result<DictationSnapshot, String> {
    let rt = app.state::<Runtime>();
    let original = {
        let a = rt.authority()?;
        a.coordinator.text(&session, true).map_err(|e| e.message)?
    };
    rt.dispatch(
        app,
        DictationCommand::EditDraft {
            session,
            text: original,
        },
    )
    .map_err(|e| e.message)
}

/// The "keep my wording" choice: the draft goes back to the request's baseline.
fn keep_wording(
    app: &tauri::AppHandle,
    session: &DictationKey,
    choice_id: &str,
) -> Result<DictationSnapshot, String> {
    let rt = app.state::<Runtime>();
    let _reservation = rt.reserve_maintenance()?;
    let preferences = app.state::<crate::settings::SettingsState>().snapshot()?;
    let connection = rt.rewrite_connection()?;
    let snapshot = {
        let mut a = rt.authority()?;
        a.coordinator.text(session, false).map_err(|e| e.message)?;
        let review = a
            .composition
            .view
            .as_ref()
            .filter(|v| &v.session == session)
            .and_then(|v| v.review.as_ref())
            .ok_or("This choice expired.")?;
        validate_review_authority(
            review,
            &connection,
            preferences.revision,
            rt.rewrite_consent_revision()?,
        )?;
        if !review.choices.iter().any(|(id, _)| id == choice_id) {
            return Err("This choice expired.".into());
        }
        let baseline = a
            .composition
            .request
            .as_ref()
            .ok_or("This baseline expired.")?
            .request
            .text
            .clone();
        a.coordinator
            .edit(session, baseline)
            .map_err(|e| e.message)?;
        if let Some(next) = a.coordinator.snapshot().session {
            a.reply.state.invalidate_for_edit(&next);
            a.selection.state.invalidate_for_edit(&next);
            a.window.state.invalidate_for_edit(&next);
            a.preparation.clear();
        }
        a.invocation.revoke();
        a.composition.clear();
        a.cleanup = None;
        a.output.invalidate_pending();
        a.mapping_result = None;
        a.code_phrase = None;
        a.coordinator.snapshot()
    };
    rt.publish(app);
    Ok(snapshot)
}

#[cfg(test)]
mod tests;
