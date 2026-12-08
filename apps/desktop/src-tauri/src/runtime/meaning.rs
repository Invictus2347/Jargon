//! Term matching: the user's downloaded meaning model, chosen in the
//! `meaning_model_id` preference and loaded off the main thread. Downloads run
//! only from an explicit request; a load failure stays in the published status.
use super::*;
use jargon_bundled_rewrite::{MeaningCommand, MeaningSnapshot};

impl Runtime {
    pub(crate) fn meaning_status(&self) -> Result<MeaningSnapshot, String> {
        self.meaning.snapshot().map_err(|e| e.to_string())
    }
    /// Sends every status change (progress, loading, ready, failed) to the window.
    pub(crate) fn observe_meaning(&self, app: &tauri::AppHandle) {
        let app = app.clone();
        let meaning = self.meaning.clone();
        self.meaning.observe(move || {
            if let Ok(snapshot) = meaning.snapshot() {
                let _ = app.emit_to("main", "meaning-status-v1", snapshot);
            }
        });
    }
    /// Brings the loaded model in line with the saved preference: at launch once
    /// settings open, and after any settings change. A choice that already
    /// matches is left alone; a failure shows in the status.
    pub(crate) fn sync_meaning(&self, desired: Option<&str>) {
        if self.meaning.selected().as_deref() != desired {
            let _ = self.meaning.activate(desired);
        }
    }
    /// Saves `id` (or off, with `None`) as the term-matching model and loads it.
    /// The model must already be downloaded. Choosing the current model again
    /// retries a load that failed. This is the one path the UI uses, and it can
    /// be called from anywhere in the host with the app handle.
    pub(crate) fn select_meaning(
        &self,
        app: &tauri::AppHandle,
        id: Option<&str>,
    ) -> Result<(), String> {
        if let Some(id) = id {
            self.meaning
                .require_downloaded(id)
                .map_err(|e| e.to_string())?;
        }
        let settings = app.state::<crate::settings::SettingsState>();
        let current = settings.snapshot()?;
        if current.preferences.meaning_model_id.as_deref() != id {
            let mut preferences = current.preferences.clone();
            preferences.meaning_model_id = id.map(str::to_owned);
            let saved = settings.save(current.revision, preferences)?;
            let _ = app.emit("settings-changed-v1", saved);
        }
        self.meaning.activate(id).map_err(|e| e.to_string())
    }
}

#[tauri::command]
pub async fn meaning_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<MeaningSnapshot, String> {
    let command: MeaningCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        1024,
        "Term matching request exceeds the limit.",
        "Unsupported term matching request.",
    )?;
    let rt = app.state::<Runtime>().inner().clone();
    match command {
        MeaningCommand::Status {} => {}
        MeaningCommand::Cancel {} => rt.meaning.cancel_download(),
        MeaningCommand::Download { id } => {
            rt.meaning.download(&id).await.map_err(|e| e.to_string())?;
        }
        MeaningCommand::Select { id } => {
            let handle = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                handle
                    .state::<Runtime>()
                    .select_meaning(&handle, id.as_deref())
            })
            .await
            .map_err(|_| "Term matching could not be changed.")??;
        }
        MeaningCommand::Remove { id } => {
            let handle = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let rt = handle.state::<Runtime>();
                let saved = handle
                    .state::<crate::settings::SettingsState>()
                    .snapshot()?
                    .preferences
                    .meaning_model_id;
                if [saved, rt.meaning.selected()].contains(&Some(id.clone())) {
                    rt.select_meaning(&handle, None)?;
                }
                rt.meaning.remove(&id).map_err(|e| e.to_string())
            })
            .await
            .map_err(|_| "The term matching model could not be removed.")??;
        }
    }
    rt.meaning_status()
}
