//! Real history bridge: native revision authority, persisted policy, and a native
//! save dialog. Restoring prepares one fresh review without invoking any model.
use super::*;
use crate::history::{HistoryHost, HistoryReply, HistorySelection, HistoryState};
use jargon_domain::history_contract::HistoryCommand;
use jargon_vault::history::{
    CompletedHistoryRevision, HistoryPolicy, HistoryRetention, HistoryRevisionIdentity,
    RestoredHistoryDraft,
};
use std::path::PathBuf;

/// Reused by the root timer/settings hooks under the same reservation ordering.
/// There is currently no organization-policy source; never invent a policy cap.
pub(crate) fn policy_from_preferences(
    preferences: &jargon_vault::Preferences,
) -> Result<HistoryPolicy, String> {
    let retention = match preferences.history_days {
        1 => HistoryRetention::OneDay,
        7 => HistoryRetention::SevenDays,
        30 => HistoryRetention::ThirtyDays,
        _ => return Err("Unsupported history retention setting.".into()),
    };
    Ok(HistoryPolicy {
        enabled: preferences.history_enabled,
        retention,
        organization_max_age_ms: None,
    })
}

struct NativeHistoryHost<'a> {
    app: &'a tauri::AppHandle,
    runtime: &'a Runtime,
    // Dismiss is permitted while capture/model work is busy, and never commits.
    reservation: Option<RuntimeReservation>,
}
impl NativeHistoryHost<'_> {
    fn generation(&self) -> Result<u32, String> {
        self.reservation
            .as_ref()
            .map(RuntimeReservation::generation)
            .ok_or_else(|| "This history action has no native reservation.".into())
    }
}
impl HistoryHost for NativeHistoryHost<'_> {
    fn policy(&self) -> Result<HistoryPolicy, String> {
        let settings = self
            .app
            .state::<crate::settings::SettingsState>()
            .snapshot()?;
        if !settings.persistent || settings.error.is_some() {
            return Err(
                "Encrypted settings are unavailable. Reopen them before using history.".into(),
            );
        }
        policy_from_preferences(&settings.preferences)
    }
    fn commit<T>(&self, operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.runtime
            .commit_maintenance(self.generation()?, operation)
    }
    fn commit_selected<T>(
        &self,
        session: HistoryRevisionIdentity,
        selection: HistorySelection,
        operation: impl FnOnce(CompletedHistoryRevision) -> Result<T, String>,
    ) -> Result<T, String> {
        let authority = self.runtime.authority()?;
        authority
            .coordinator
            .commit_if_generation(self.generation()?, || {
                let key = DictationKey {
                    session_id: session.session_id,
                    generation: session.generation,
                    revision_id: session.revision_id,
                };
                let revision = authority
                    .coordinator
                    .history_revision(&key, selection == HistorySelection::Original)
                    .map_err(|e| e.message)?;
                operation(revision)
            })
    }
    fn commit_restore(
        &self,
        prepare: impl FnOnce() -> Result<RestoredHistoryDraft, String>,
    ) -> Result<(), String> {
        {
            let mut authority = self.runtime.authority()?;
            let generation = self.generation()?;
            authority
                .coordinator
                .commit_if_generation(generation, || Ok(()))?;
            if authority.retry.is_some() || authority.coordinator.is_busy() {
                return Err(
                    "Dismiss or cancel the current recording before restoring history.".into(),
                );
            }
            let restored = prepare()?;
            authority
                .coordinator
                .begin_history_review(generation, uuid::Uuid::new_v4().to_string(), restored)
                .map_err(|e| e.message)?;
            authority.retry = None;
            authority.recognition = None;
            authority.cleanup = None;
            authority.selection.clear();
            authority.audio_deadline = None;
            authority.mappings = None;
            authority.mapping_options = ResolveOptions::default();
            authority.mapping_result = None;
            authority.code_phrase = None;
            authority.output.clear();
            authority.composition.clear();
        }
        // Broker callbacks can acquire authority. Purge only after unlocking;
        // our reservation still prevents a new recording during this cleanup.
        self.runtime.insertion.purge();
        self.runtime.publish(self.app);
        Ok(())
    }
    fn choose_export_destination(&self) -> Result<Option<PathBuf>, String> {
        choose_destination(self.app)
    }
}

fn choose_destination(app: &tauri::AppHandle) -> Result<Option<PathBuf>, String> {
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        let selected = Ok(jargon_domain::native::pick_history_file());
        #[cfg(not(target_os = "macos"))]
        let selected = Err("Native history export is not available on this platform.".into());
        let _ = send.send(selected);
    })
    .map_err(|_| "Could not open the native history export dialog.")?;
    receive
        .recv()
        .map_err(|_| "The history export dialog closed unexpectedly.".to_string())?
}

#[tauri::command]
pub async fn history_ipc(app: tauri::AppHandle, payload: String) -> Result<HistoryReply, String> {
    let command: HistoryCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        16 * 1024,
        "History request exceeds the limit.",
        "Unsupported history request.",
    )?;
    tauri::async_runtime::spawn_blocking(move || {
        let runtime = app.state::<Runtime>();
        if runtime.expire_session() {
            runtime.publish(&app);
        }
        let reservation = if matches!(command, HistoryCommand::Dismiss {}) {
            None
        } else {
            Some(runtime.reserve_maintenance()?)
        };
        let host = NativeHistoryHost {
            app: &app,
            runtime: &runtime,
            reservation,
        };
        app.state::<HistoryState>().handle(&host, &payload)
    })
    .await
    .map_err(|_| "The history operation could not finish.".to_string())?
}
