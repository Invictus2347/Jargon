//! Native encrypted personal mapping operations. No renderer paths or SQL.
use jargon_domain::json_payload::encode;
use jargon_mappings::{
    DeleteMapping, MappingPreviewRequest, MappingRepository, MappingWrite, RestoreMapping,
};
use jargon_vault::Vault;
use serde::Deserialize;
use tauri::{Emitter, Manager};
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum LibraryCommand {
    List {},
    Save { write: MappingWrite },
    Delete { write: DeleteMapping },
    Restore { write: RestoreMapping },
    History { mapping_id: String },
    Preview { request: MappingPreviewRequest },
}
#[tauri::command]
pub async fn library_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: LibraryCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        256 * 1024,
        "The library request exceeds the supported limit.",
        "Unsupported library request.",
    )?;
    tauri::async_runtime::spawn_blocking(move || match command {
        LibraryCommand::Preview { request } => preview(&app, request),
        LibraryCommand::List {} => in_vault(&app, |vault| encode(load(vault)?, NOT_ENCODED)),
        LibraryCommand::History { mapping_id } => in_vault(&app, |vault| {
            serde_json::to_value(
                MappingRepository::history(vault, &mapping_id).map_err(|e| e.to_string())?,
            )
            .map_err(|_| "Could not encode mapping history.".into())
        }),
        LibraryCommand::Save { write } => mutate(&app, |vault| {
            MappingRepository::save(vault, write).map_err(|e| e.to_string())?;
            Ok(())
        }),
        LibraryCommand::Delete { write } => mutate(&app, |vault| {
            MappingRepository::delete(vault, write).map_err(|e| e.to_string())
        }),
        LibraryCommand::Restore { write } => mutate(&app, |vault| {
            MappingRepository::restore(vault, write).map_err(|e| e.to_string())?;
            Ok(())
        }),
    })
    .await
    .map_err(|_| "The library operation could not finish.".to_string())?
}
/// Matching is pure and bounded, but must not hold the vault/settings mutex while recording,
/// privacy purge or configuration needs it.
fn preview(
    app: &tauri::AppHandle,
    request: MappingPreviewRequest,
) -> Result<serde_json::Value, String> {
    let library = in_vault(app, load)?;
    serde_json::to_value(jargon_mappings::preview(&library, request).map_err(|e| e.to_string())?)
        .map_err(|_| "Could not encode mapping preview.".into())
}
fn in_vault<T>(
    app: &tauri::AppHandle,
    operation: impl FnOnce(&mut Vault) -> Result<T, String>,
) -> Result<T, String> {
    app.state::<crate::settings::SettingsState>()
        .with_vault(operation)
}
fn load(vault: &mut Vault) -> Result<jargon_mappings::LibraryState, String> {
    MappingRepository::load(vault).map_err(|e| e.to_string())
}
const NOT_ENCODED: &str = "Could not encode the library response.";
/// A change holds a maintenance reservation and announces the new library once it lands.
fn mutate(
    app: &tauri::AppHandle,
    change: impl FnOnce(&mut Vault) -> Result<(), String>,
) -> Result<serde_json::Value, String> {
    let _reservation = app
        .state::<crate::runtime::Runtime>()
        .reserve_maintenance()?;
    let result = in_vault(app, |vault| {
        change(vault)?;
        encode(load(vault)?, NOT_ENCODED)
    });
    if result.is_ok() {
        let _ = app.emit("library-changed-v1", ());
    }
    result
}
