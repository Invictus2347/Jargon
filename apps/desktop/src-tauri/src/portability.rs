//! Native picker, ephemeral preview capability and atomic personal library IO.
use jargon_mappings::{
    ImportChoice, ImportPreview, MappingRepository, PortableFormat, VersionRef, MAX_IMPORT_BYTES,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
struct Pending {
    token: String,
    generation: u32,
    expires: Instant,
    preview: ImportPreview,
}
#[derive(Default)]
struct PreviewSlot {
    epoch: u64,
    pending: Option<Pending>,
}
impl PreviewSlot {
    fn publish(&mut self, expected_epoch: u64, pending: Pending) -> Result<(), String> {
        if self.epoch != expected_epoch {
            return Err("Import preview was dismissed. Choose the file again.".into());
        }
        self.pending = Some(pending);
        Ok(())
    }
}
#[derive(Default)]
pub struct PortabilityState(Mutex<PreviewSlot>);
impl PortabilityState {
    fn begin_preview(&self) -> Result<u64, String> {
        let mut slot = self.0.lock().map_err(|_| "Import preview unavailable.")?;
        slot.epoch = slot
            .epoch
            .checked_add(1)
            .ok_or("Restart Jargon before importing again.")?;
        slot.pending = None;
        Ok(slot.epoch)
    }
    pub fn purge(&self) {
        if let Ok(mut slot) = self.0.lock() {
            slot.epoch = slot.epoch.saturating_add(1);
            slot.pending = None;
        }
    }
    pub fn expire(&self) {
        if let Ok(mut slot) = self.0.lock() {
            if slot
                .pending
                .as_ref()
                .is_some_and(|p| Instant::now() >= p.expires)
            {
                slot.pending = None;
            }
        }
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Preview {
        format: PortableFormat,
    },
    Apply {
        token: String,
        choices: Vec<ImportChoice>,
    },
    Export {
        format: PortableFormat,
        selected: Vec<VersionRef>,
    },
    Dismiss {},
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    token: String,
    preview: ImportPreview,
    expires_in_seconds: u32,
}
fn pick(
    app: &tauri::AppHandle,
    saving: bool,
    format: PortableFormat,
) -> Result<Option<PathBuf>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        let path = jargon_domain::native::pick_library_file(saving, format == PortableFormat::Csv);
        #[cfg(not(target_os = "macos"))]
        let path = None;
        let _ = tx.send(path);
    })
    .map_err(|_| "The file dialog could not open.")?;
    rx.recv()
        .map_err(|_| "The file dialog closed unexpectedly.".into())
}
fn atomic_export(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let parent = path.parent().ok_or("Export location is unavailable.")?;
    let temp = parent.join(format!(".jargon-export-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|_| "Could not create the export file.")?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| "Could not save the complete export.")?;
        std::fs::rename(&temp, path)
            .map_err(|_| "Could not move the completed export into place.")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}
#[tauri::command]
pub async fn portability_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: Command = jargon_domain::json_payload::decode_bounded(
        &payload,
        512 * 1024,
        "Library transfer request is too large.",
        "Unsupported library transfer request.",
    )?;
    tauri::async_runtime::spawn_blocking(move || {
        let store = app.state::<PortabilityState>();
        store.expire();
        match command {
            Command::Dismiss {} => {
                store.purge();
                Ok(serde_json::Value::Null)
            }
            Command::Preview { format } => preview(&app, &store, format),
            Command::Apply { token, choices } => apply(&app, &store, token, choices),
            Command::Export { format, selected } => export(&app, &store, format, selected),
        }
    })
    .await
    .map_err(|_| "Library transfer could not finish.".to_string())?
}
type Reserved<'a> = (
    tauri::State<'a, crate::runtime::Runtime>,
    crate::runtime::RuntimeReservation,
    tauri::State<'a, crate::settings::SettingsState>,
);
/// Every transfer but dismissal holds a maintenance reservation for its whole run.
fn reserve(app: &tauri::AppHandle) -> Result<Reserved<'_>, String> {
    let runtime = app.state::<crate::runtime::Runtime>();
    let reservation = runtime.reserve_maintenance()?;
    let settings = app.state::<crate::settings::SettingsState>();
    Ok((runtime, reservation, settings))
}
fn preview(
    app: &tauri::AppHandle,
    store: &PortabilityState,
    format: PortableFormat,
) -> Result<serde_json::Value, String> {
    let (runtime, reservation, settings) = reserve(app)?;
    let operation_epoch = store.begin_preview()?;
    let Some(path) = pick(app, false, format)? else {
        return Ok(serde_json::Value::Null);
    };
    let file = std::fs::File::open(path).map_err(|_| "Could not open the selected file.")?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the selected file.")?;
    let library = settings.with_vault(|v| MappingRepository::load(v).map_err(|e| e.to_string()))?;
    let preview =
        jargon_mappings::preview_import(&library, &bytes, format).map_err(|e| e.to_string())?;
    let mut slot = store.0.lock().map_err(|_| "Import preview unavailable.")?;
    if runtime.snapshot()?.generation != reservation.generation() {
        return Err("Import cancelled because the session changed. Choose the file again.".into());
    }
    let token = uuid::Uuid::new_v4().to_string();
    slot.publish(
        operation_epoch,
        Pending {
            token: token.clone(),
            generation: reservation.generation(),
            expires: Instant::now() + Duration::from_secs(300),
            preview: preview.clone(),
        },
    )?;
    serde_json::to_value(Session {
        token,
        preview,
        expires_in_seconds: 300,
    })
    .map_err(|_| "Could not encode the preview.".into())
}
fn apply(
    app: &tauri::AppHandle,
    store: &PortabilityState,
    token: String,
    choices: Vec<ImportChoice>,
) -> Result<serde_json::Value, String> {
    let (runtime, reservation, settings) = reserve(app)?;
    let mut slot = store.0.lock().map_err(|_| "Import preview unavailable.")?;
    let pending = slot
        .pending
        .as_ref()
        .ok_or("Import preview expired. Choose the file again.")?;
    if pending.token != token
        || pending.generation != reservation.generation()
        || Instant::now() >= pending.expires
    {
        return Err("Import preview expired or changed. Choose the file again.".into());
    }
    let selected =
        jargon_mappings::select_import(&pending.preview, &choices).map_err(|e| e.to_string())?;
    let base = pending.preview.base_epoch;
    let library = runtime.commit_maintenance(reservation.generation(), || {
        settings.with_vault(|v| {
            MappingRepository::import(v, base, selected).map_err(|e| e.to_string())?;
            MappingRepository::load(v).map_err(|e| e.to_string())
        })
    })?;
    slot.pending = None;
    let _ = app.emit("library-changed-v1", ());
    serde_json::to_value(library).map_err(|_| "Could not encode the imported library.".into())
}
fn export(
    app: &tauri::AppHandle,
    store: &PortabilityState,
    format: PortableFormat,
    selected: Vec<VersionRef>,
) -> Result<serde_json::Value, String> {
    let (runtime, reservation, settings) = reserve(app)?;
    let operation_epoch = store.0.lock().map_err(|_| "Export unavailable.")?.epoch;
    let library = settings.with_vault(|v| MappingRepository::load(v).map_err(|e| e.to_string()))?;
    let bytes =
        jargon_mappings::export_library(&library, &selected, format).map_err(|e| e.to_string())?;
    let Some(path) = pick(app, true, format)? else {
        return Ok(serde_json::Value::Bool(false));
    };
    let slot = store.0.lock().map_err(|_| "Export unavailable.")?;
    if slot.epoch != operation_epoch {
        return Err("Export cancelled because the library transfer was dismissed.".into());
    }
    runtime.commit_maintenance(reservation.generation(), || atomic_export(&path, &bytes))?;
    Ok(serde_json::Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_preview_drops_content_and_capability() {
        let store = PortabilityState(Mutex::new(PreviewSlot {
            epoch: 0,
            pending: Some(Pending {
                token: "expired".into(),
                generation: 1,
                expires: Instant::now(),
                preview: ImportPreview {
                    base_epoch: 0,
                    rows: vec![],
                    warnings: vec!["private fixture".into()],
                },
            }),
        }));
        store.expire();
        assert!(store.0.lock().unwrap().pending.is_none());
    }
    #[test]
    fn dismissed_pending_picker_cannot_repopulate_preview() {
        let store = PortabilityState::default();
        let operation = store.begin_preview().unwrap();
        store.purge();
        let pending = Pending {
            token: "late".into(),
            generation: 1,
            expires: Instant::now() + Duration::from_secs(300),
            preview: ImportPreview {
                base_epoch: 0,
                rows: vec![],
                warnings: vec![],
            },
        };
        let mut slot = store.0.lock().unwrap();
        assert!(slot.publish(operation, pending).is_err());
        assert!(slot.pending.is_none());
    }
    #[test]
    fn atomic_export_preserves_destination_on_failure_and_leaves_no_partial_file() {
        let dir = std::env::temp_dir().join(format!("jargon-export-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let destination = dir.join("library.json");
        atomic_export(&destination, b"complete export").unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), b"complete export");
        let blocked = dir.join("directory");
        std::fs::create_dir(&blocked).unwrap();
        assert!(atomic_export(&blocked, b"must not leak partial file").is_err());
        assert!(blocked.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
