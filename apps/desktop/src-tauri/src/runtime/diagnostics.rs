//! Root instruments native stage/outcome enums only; renderer cannot append events.
use super::*;
use jargon_domain::diagnostics::{
    decode_command, DiagnosticsCommand, DiagnosticsSnapshot, DiagnosticsStore,
};
use std::path::PathBuf;
pub struct DiagnosticsState(pub Mutex<DiagnosticsStore>);
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}
fn choose_destination(app: &tauri::AppHandle) -> Result<Option<PathBuf>, String> {
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        let selected = Ok(jargon_domain::native::pick_diagnostics_file());
        #[cfg(not(target_os = "macos"))]
        let selected = Err("Native diagnostics export is unavailable on this platform.".into());
        let _ = send.send(selected);
    })
    .map_err(|_| "Could not open the diagnostics save dialog.")?;
    receive
        .recv()
        .map_err(|_| "The diagnostics save dialog closed unexpectedly.".to_string())?
}
#[tauri::command]
pub async fn diagnostics_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<DiagnosticsSnapshot, String> {
    let command = decode_command(&payload)?;
    let rt = app.state::<Runtime>().inner().clone();
    // Capture generation before queueing; a pre-purge task never adopts fresh authority.
    let generation = rt.snapshot()?.generation;
    tauri::async_runtime::spawn_blocking(move || {
        let destination = if let DiagnosticsCommand::ChooseDestination { ref preview_id } = command
        {
            {
                let authority = rt.authority()?;
                authority.coordinator.commit_if_generation(generation, || {
                    let state = app.state::<DiagnosticsState>();
                    let mut store = state.0.lock().map_err(|_| "Diagnostics unavailable.")?;
                    store.bind_generation(generation);
                    let snapshot = store.snapshot(now());
                    if snapshot
                        .preview
                        .as_ref()
                        .is_some_and(|p| &p.id == preview_id)
                    {
                        Ok(())
                    } else {
                        Err("Diagnostics review expired.".into())
                    }
                })?;
            }
            Some(choose_destination(&app)?)
        } else {
            None
        };
        let authority = rt.authority()?;
        authority.coordinator.commit_if_generation(generation, || {
            let state = app.state::<DiagnosticsState>();
            let mut store = state.0.lock().map_err(|_| "Diagnostics unavailable.")?;
            store.bind_generation(generation);
            let _ = store.snapshot(now());
            match command {
                DiagnosticsCommand::Get {} => {}
                DiagnosticsCommand::Prepare {} => store.prepare(now())?,
                DiagnosticsCommand::ChooseDestination { preview_id } => {
                    store.select_destination(&preview_id, destination.flatten())?
                }
                DiagnosticsCommand::Confirm {
                    preview_id,
                    destination_id,
                } => store.confirm(&preview_id, &destination_id, now())?,
                DiagnosticsCommand::Cancel {} => store.cancel(),
                DiagnosticsCommand::Clear {} => store.clear()?,
                DiagnosticsCommand::SetEnabled { enabled } => store.set_enabled(enabled)?,
            }
            Ok(store.snapshot(now()))
        })
    })
    .await
    .map_err(|_| "Diagnostics worker unavailable.".to_string())?
}

/// Call at a native stage boundary. Errors are deliberately isolated from product work.
pub(crate) fn record(
    app: &tauri::AppHandle,
    stage: jargon_domain::diagnostics::DiagnosticStage,
    outcome: jargon_domain::diagnostics::DiagnosticOutcome,
    duration_ms: u32,
) {
    use jargon_domain::diagnostics::{
        DiagnosticEvent, DiagnosticLengthBucket, DiagnosticModelVersion, DiagnosticVersions,
    };
    if let Some(state) = app.try_state::<DiagnosticsState>() {
        if let Ok(mut store) = state.0.lock() {
            let stamp = now();
            let _ = store.append(
                DiagnosticEvent::record(
                    stamp,
                    stage,
                    outcome,
                    duration_ms,
                    1,
                    DiagnosticLengthBucket::Empty,
                    DiagnosticVersions {
                        app: [0, 1, 0],
                        runtime_schema: 2,
                        model: DiagnosticModelVersion::Unknown,
                        policy: 3,
                    },
                ),
                stamp,
            );
        }
    }
}

pub(super) fn cancel_preview(app: &tauri::AppHandle) {
    if let Some(state) = app.try_state::<DiagnosticsState>() {
        if let Ok(mut store) = state.0.lock() {
            store.cancel();
        }
    }
}

pub(super) fn remote_outcome(
    error: &jargon_direct_api::Error,
) -> jargon_domain::diagnostics::DiagnosticOutcome {
    use jargon_direct_api::ErrorCode as E;
    use jargon_domain::diagnostics::DiagnosticOutcome as O;
    match error.code {
        E::Cancelled => O::Cancelled,
        E::Authentication | E::InvalidCredential => O::Authentication,
        E::QuotaExhausted => O::QuotaExhausted,
        E::RateLimited => O::RateLimited,
        E::Timeout => O::TimedOut,
        E::ProviderUnavailable | E::Overloaded | E::ConnectionLost => O::ProviderUnavailable,
        E::MalformedResponse | E::ResponseTooLarge | E::TruncatedResponse | E::ModelMismatch => {
            O::InvalidResponse
        }
        E::ConsentRequired
        | E::ConsentRevoked
        | E::RoutingChanged
        | E::DisallowedProcessor
        | E::RouteUnverified
        | E::RedirectRejected
        | E::UnsupportedModality => O::PolicyDenied,
        _ => O::Failed,
    }
}
pub(super) fn speech_outcome(
    error: &jargon_speech::SpeechError,
) -> jargon_domain::diagnostics::DiagnosticOutcome {
    use jargon_domain::diagnostics::DiagnosticOutcome as O;
    use jargon_speech::SpeechError as E;
    match error {
        E::Cancelled => O::Cancelled,
        E::InsufficientMemory => O::MemoryPressure,
        E::Timeout => O::TimedOut,
        E::NoSelection | E::NotInstalled(_) | E::UnknownModel(_) => O::ModelUnavailable,
        E::DiskFull | E::DiskSpace { .. } | E::Io(_) => O::StorageUnavailable,
        E::InvalidAudio => O::InvalidResponse,
        _ => O::Failed,
    }
}

pub(super) fn elapsed(start: Instant) -> u32 {
    start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn errors_remain_distinct_without_raw_error_text() {
        use jargon_domain::diagnostics::DiagnosticOutcome as O;
        for (code, expected) in [
            (
                jargon_direct_api::ErrorCode::Authentication,
                O::Authentication,
            ),
            (
                jargon_direct_api::ErrorCode::QuotaExhausted,
                O::QuotaExhausted,
            ),
            (jargon_direct_api::ErrorCode::Cancelled, O::Cancelled),
            (
                jargon_direct_api::ErrorCode::MalformedResponse,
                O::InvalidResponse,
            ),
            (
                jargon_direct_api::ErrorCode::Overloaded,
                O::ProviderUnavailable,
            ),
            // The provider refusing a request is not a Jargon policy decision.
            (jargon_direct_api::ErrorCode::InvalidRequest, O::Failed),
            (jargon_direct_api::ErrorCode::InputTooLarge, O::Failed),
        ] {
            assert_eq!(
                remote_outcome(&jargon_direct_api::Error {
                    code,
                    request_may_have_been_received: false,
                    usage_may_have_been_charged: false
                }),
                expected
            );
        }
        assert_eq!(
            speech_outcome(&jargon_speech::SpeechError::Cancelled),
            O::Cancelled
        );
        assert_eq!(
            speech_outcome(&jargon_speech::SpeechError::InsufficientMemory),
            O::MemoryPressure
        );
    }
}
