//! Native recognition preferences and explicitly reviewed spacing-only cleanup.
use super::*;
use jargon_domain::recognition_controls::{
    decode_recognition_command, preview_cleanup_with_literal, RecognitionCommand, RecognitionReply,
    RecognitionRepository,
};

fn snapshot(app: &tauri::AppHandle, rt: &Runtime) -> Result<RecognitionReply, String> {
    let a = rt.authority()?;
    let snapshot = app
        .state::<crate::settings::SettingsState>()
        .with_vault(|vault| RecognitionRepository::load(vault))?;
    let session = a.coordinator.snapshot().session;
    let cleanup_eligible = session.as_ref().is_some_and(|key| {
        preview_cleanup_with_literal(&a.coordinator, key, a.mapping_options.literal).is_ok()
    });
    let draft_kind = session.as_ref().and_then(|key| {
        a.coordinator
            .history_revision(key, false)
            .ok()
            .map(|r| r.revision_kind)
    });
    Ok(RecognitionReply::Settings {
        draft_kind,
        snapshot,
        session,
        cleanup_eligible,
        session_receipt: a.recognition.as_ref().map(|r| r.receipt()),
    })
}

#[tauri::command]
pub async fn recognition_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<RecognitionReply, String> {
    let command = decode_recognition_command(&payload)?;
    tauri::async_runtime::spawn_blocking(move || {
        let rt = app.state::<Runtime>();
        if rt.expire_session() {
            rt.publish(&app);
        }
        match command {
            RecognitionCommand::Get {} => snapshot(&app, &rt),
            RecognitionCommand::DismissCleanup { session } => dismiss_cleanup(&rt, &session),
            RecognitionCommand::Save {
                expected_revision,
                config,
            } => save(&app, &rt, expected_revision, config),
            RecognitionCommand::PreviewCleanup { session } => preview_cleanup(&rt, &session),
            RecognitionCommand::ApplyCleanup { session } => apply_cleanup(&app, &rt, &session),
        }
    })
    .await
    .map_err(|_| "Recognition operation did not finish.".to_string())?
}
fn dismiss_cleanup(rt: &Runtime, session: &DictationKey) -> Result<RecognitionReply, String> {
    let mut authority = rt.authority()?;
    if authority
        .cleanup
        .as_ref()
        .is_some_and(|p| p.session() == session)
    {
        authority.cleanup = None;
    }
    Ok(RecognitionReply::Dismissed {})
}
fn save(
    app: &tauri::AppHandle,
    rt: &Runtime,
    expected_revision: u64,
    config: jargon_domain::recognition_controls::RecognitionConfig,
) -> Result<RecognitionReply, String> {
    let reservation = rt.reserve_maintenance()?;
    rt.commit_maintenance(reservation.generation(), || {
        let model = rt
            .speech
            .status()
            .map_err(|e| e.to_string())?
            .selected_model_id
            .ok_or("Select a speech model before changing recognition hints.")?;
        app.state::<crate::settings::SettingsState>()
            .with_vault(|vault| {
                RecognitionRepository::save(vault, expected_revision, config, &model)
            })?;
        Ok(())
    })?;
    snapshot(app, rt)
}
fn preview_cleanup(rt: &Runtime, session: &DictationKey) -> Result<RecognitionReply, String> {
    let reservation = rt.reserve_maintenance()?;
    let mut a = rt.authority()?;
    a.coordinator
        .commit_if_generation(reservation.generation(), || Ok(()))?;
    let proposal = preview_cleanup_with_literal(&a.coordinator, session, a.mapping_options.literal)
        .map_err(|e| e.message)?;
    let preview = proposal.view();
    a.cleanup = Some(proposal);
    Ok(RecognitionReply::Preview { preview })
}
fn apply_cleanup(
    app: &tauri::AppHandle,
    rt: &Runtime,
    session: &DictationKey,
) -> Result<RecognitionReply, String> {
    let reservation = rt.reserve_maintenance()?;
    let current = {
        let mut a = rt.authority()?;
        a.coordinator
            .commit_if_generation(reservation.generation(), || Ok(()))?;
        let proposal =
            jargon_domain::recognition_controls::take_cleanup_for(&mut a.cleanup, session)?;
        let literal = a.mapping_options.literal;
        proposal
            .apply_with_literal(&mut a.coordinator, literal)
            .map_err(|e| e.message)?;
        if let Some(next) = a.coordinator.snapshot().session {
            a.reply.state.invalidate_for_edit(&next);
            a.selection.state.invalidate_for_edit(&next);
            a.window.state.invalidate_for_edit(&next);
            a.invocation.revoke();
            a.preparation.clear();
        }
        a.output.clear();
        a.composition.clear();
        a.mapping_result = None;
        a.code_phrase = None;
        a.coordinator
            .snapshot()
            .session
            .ok_or("The draft expired.")?
    };
    rt.insertion.purge();
    rt.publish(app);
    Ok(RecognitionReply::Applied { session: current })
}
