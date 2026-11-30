//! Code phrase session authority. UI requests select pinned versions only.
use super::*;
use jargon_mappings::{CodePhraseOutcome, CodePhraseResult, MappingPreviewRequest, VersionRef};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum PhraseCommand {
    Get {
        session: DictationKey,
    },
    Invoke {
        version: VersionRef,
    },
    Choose {
        session: DictationKey,
        version: VersionRef,
    },
    Sample {},
    Preview {
        request: Box<MappingPreviewRequest>,
    },
}
#[derive(Serialize)]
pub struct PhraseState {
    snapshot: DictationSnapshot,
    result: Option<CodePhraseResult>,
}
pub(super) fn summary(result: &CodePhraseResult) -> MappingSummary {
    MappingSummary {
        applied_count: u32::from(result.expanded.is_some()),
        version_ids: result
            .expanded
            .iter()
            .map(|x| x.version.version_id.clone())
            .collect(),
        requires_review: true,
        notice: Some(
            if result.outcome == CodePhraseOutcome::Conflict {
                "Several saved entries match. Choose a definition or keep your wording."
            } else {
                "Saved text prepared for review. No account was accessed or action executed."
            }
            .into(),
        ),
    }
}
impl Runtime {
    fn phrase_state(&self, session: &DictationKey) -> Result<PhraseState, String> {
        self.expire_session();
        let a = self.authority()?;
        a.coordinator.text(session, true).map_err(|e| e.message)?;
        Ok(PhraseState {
            snapshot: a.coordinator.snapshot(),
            result: a.code_phrase.clone(),
        })
    }
    fn invoke_phrase(
        &self,
        app: &tauri::AppHandle,
        version: VersionRef,
    ) -> Result<PhraseState, String> {
        let reservation = self.reserve_maintenance()?;
        let settings = app.state::<crate::settings::SettingsState>();
        let preferences = settings.snapshot()?.preferences;
        if !preferences.mappings_enabled {
            return Err("Enable Use my mappings before invoking a code phrase.".into());
        }
        let library = settings
            .with_vault(|vault| MappingRepository::load(vault).map_err(|e| e.to_string()))?;
        let selected = library
            .entries
            .iter()
            .find(|v| v.reference() == version)
            .ok_or("This saved version changed. Refresh the library and select it again.")?;
        let trigger = selected
            .draft
            .aliases
            .first()
            .ok_or("The saved trigger is missing.")?
            .text
            .clone();
        // Deliberately choosing a library entry selects its own domain; no domain
        // is inferred from speech, page title or unrelated application contents.
        let frozen = library
            .freeze(selected.draft.domain.as_deref())
            .map_err(|e| e.to_string())?;
        let options = ResolveOptions::default();
        let result = frozen
            .invoke_selected_instruction(&trigger, &options, &version)
            .map_err(|e| e.to_string())?;
        if result.outcome != CodePhraseOutcome::Review {
            return Err(
                "This code phrase is not currently eligible. Check that it is enabled.".into(),
            );
        }
        let response = {
            let mut a = self.authority()?;
            if a.retry.is_some() || a.coordinator.is_busy() {
                return Err(
                    "Dismiss or cancel the current recording before choosing a code phrase.".into(),
                );
            }
            a.coordinator
                .begin_selected_phrase(
                    reservation.1,
                    uuid::Uuid::new_v4().to_string(),
                    trigger,
                    result.mapped_text.clone(),
                    summary(&result),
                )
                .map_err(|e| e.message)?;
            a.output.clear();
            a.cleanup = None;
            a.composition.clear();
            a.recognition = None;
            a.invalidate_screenshot();
            a.invalidate_reply();
            a.selection.clear();
            a.window.clear();
            a.invocation.revoke();
            a.preparation.clear();
            a.cleanup = None;
            a.mappings = Some(Arc::new(frozen));
            a.mapping_options = options;
            a.mapping_result = None;
            a.code_phrase = Some(result.clone());
            PhraseState {
                snapshot: a.coordinator.snapshot(),
                result: Some(result),
            }
        };
        self.publish(app);
        Ok(response)
    }
    fn choose_phrase(
        &self,
        app: &tauri::AppHandle,
        session: DictationKey,
        version: VersionRef,
    ) -> Result<PhraseState, String> {
        self.expire_session();
        let (frozen, options, original) = {
            let a = self.authority()?;
            let original = a.coordinator.text(&session, true).map_err(|e| e.message)?;
            let result = a
                .code_phrase
                .as_ref()
                .ok_or("There is no pending code phrase choice.")?;
            if result.outcome != CodePhraseOutcome::Conflict
                || !result.candidates.iter().any(|c| c.version == version)
            {
                return Err(
                    "This choice is no longer pending. Your current text was preserved.".into(),
                );
            }
            (
                a.mappings
                    .clone()
                    .ok_or("The saved library snapshot expired.")?,
                a.mapping_options.clone(),
                original,
            )
        };
        let result = frozen
            .choose_code_phrase_candidate(&original, &options, &version)
            .map_err(|e| e.to_string())?;
        let response = {
            let mut a = self.authority()?;
            // A concurrent edit, dismissal or other choice invalidates this key.
            a.coordinator
                .apply_exact_expansion(&session, result.mapped_text.clone())
                .map_err(|e| e.message)?;
            a.output.invalidate_pending();
            a.cleanup = None;
            a.composition.clear();
            a.code_phrase = Some(result.clone());
            a.mapping_result = None;
            a.coordinator.set_mapping_summary(summary(&result));
            if let Some(next) = a.coordinator.snapshot().session {
                a.reply.state.invalidate_for_edit(&next);
                a.selection.state.invalidate_for_edit(&next);
                a.window.state.invalidate_for_edit(&next);
                a.invocation.revoke();
                a.preparation.clear();
            }
            PhraseState {
                snapshot: a.coordinator.snapshot(),
                result: Some(result),
            }
        };
        self.publish(app);
        Ok(response)
    }
}
#[tauri::command]
pub async fn phrase_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: PhraseCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        256 * 1024,
        "The code phrase request is too large.",
        "Unsupported code phrase request.",
    )?;
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        let response = match command {
            PhraseCommand::Get { session } => serde_json::to_value(runtime.phrase_state(&session)?),
            PhraseCommand::Invoke { version } => {
                serde_json::to_value(runtime.invoke_phrase(&app, version)?)
            }
            PhraseCommand::Choose { session, version } => {
                serde_json::to_value(runtime.choose_phrase(&app, session, version)?)
            }
            PhraseCommand::Sample {} => serde_json::to_value(jargon_mappings::sample_phrase()),
            PhraseCommand::Preview { request } => {
                let library =
                    app.state::<crate::settings::SettingsState>()
                        .with_vault(|vault| {
                            MappingRepository::load(vault).map_err(|e| e.to_string())
                        })?;
                serde_json::to_value(
                    jargon_mappings::preview_instruction(&library, *request)
                        .map_err(|e| e.to_string())?,
                )
            }
        };
        response.map_err(|_| "Could not encode the code phrase response.".into())
    })
    .await
    .map_err(|_| "The code phrase operation could not finish.".to_string())?
}
