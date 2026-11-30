//! Profile mutations are serialized with native capture and review authority.
use super::*;
use jargon_domain::style_profiles::{
    decode_profile_command, resolve_profiles, ProfileAdmission, ProfileCommand, ProfileReply,
    ProfileRepository,
};
fn snapshot(app: &tauri::AppHandle) -> Result<ProfileReply, String> {
    let settings = app.state::<crate::settings::SettingsState>();
    let prefs = settings.snapshot()?;
    let snapshot = settings.with_vault(|vault| ProfileRepository::load(vault))?;
    let resolved = resolve_profiles(
        &snapshot,
        prefs.preferences.mapping_domain.as_deref(),
        &prefs.preferences,
        None,
        u32::try_from(prefs.revision).map_err(|_| "Settings revision exhausted.")?,
    )?;
    Ok(ProfileReply { snapshot, resolved })
}
#[tauri::command]
pub async fn profile_ipc(app: tauri::AppHandle, payload: String) -> Result<ProfileReply, String> {
    let command = decode_profile_command(&payload)?;
    let rt = app.state::<Runtime>().inner().clone();
    // Admission happens before scheduling. Queued work must not acquire a new
    // post-purge generation when the blocking pool eventually starts it.
    let reservation = if matches!(command, ProfileCommand::Get {}) {
        None
    } else {
        Some(rt.reserve_maintenance()?)
    };
    let generation = match &reservation {
        Some(reservation) => reservation.generation(),
        None => rt.snapshot()?.generation,
    };
    let admission = ProfileAdmission::new(generation);
    tauri::async_runtime::spawn_blocking(move || {
        let _reservation = reservation;
        if matches!(command, ProfileCommand::Get {}) {
            let authority = rt.authority()?;
            return admission.run(&authority.coordinator, || snapshot(&app));
        }
        {
            let mut authority = rt.authority()?;
            admission.run(&authority.coordinator, || {
                app.state::<crate::settings::SettingsState>()
                    .with_vault(|vault| ProfileRepository::execute(vault, &command))
            })?;
            authority.composition.clear();
            authority.output.clear();
            authority.cleanup = None;
        }
        rt.publish_composition(&app);
        rt.publish(&app);
        let authority = rt.authority()?;
        admission.run(&authority.coordinator, || snapshot(&app))
    })
    .await
    .map_err(|_| "Profile worker unavailable.".to_string())?
}
