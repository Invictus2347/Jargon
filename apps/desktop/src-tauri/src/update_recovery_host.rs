//! No installed-app writes until a packaged signed helper and production trust are admitted.
use jargon_domain::update_recovery::{UpdateCommand, UpdateController, UpdateView};
use tauri::{Emitter, Manager};
#[derive(Default)]
pub struct UpdateState(pub std::sync::Arc<UpdateController>);
#[derive(Clone, serde::Serialize)]
pub struct StartupUpdate {
    pub block_store_open: bool,
    pub health_required: bool,
}
impl UpdateState {
    pub fn new(
        app: tauri::AppHandle,
        app_data: std::path::PathBuf,
        installed_bundle: std::path::PathBuf,
        store_process: std::sync::Arc<jargon_domain::update_recovery::StoreProcessLease>,
    ) -> Result<Self, String> {
        use jargon_domain::update_recovery::{
            active_token, NativeUpdateDriver, TransactionBackend,
        };
        let driver = crate::update_recovery_driver::PlatformUpdateDriver::new(
            app,
            app_data,
            installed_bundle,
            store_process,
        )
        .map_err(|e| e.to_string())?;
        let token = active_token(driver.layout()).map_err(|e| e.to_string())?;
        let backend = if let Some(token) = token {
            TransactionBackend::resume(driver, &token).map_err(|e| e.to_string())?
        } else {
            TransactionBackend::new(driver)
        };
        Ok(Self(std::sync::Arc::new(UpdateController::new(Box::new(
            backend,
        )))))
    }
    /// Run before ordinary settings/history open. An error must block opening until
    /// the journal can be inspected; never turn unknown recovery into fresh stores.
    pub fn startup_probe(&self) -> Result<StartupUpdate, String> {
        use jargon_domain::update_recovery::UpdatePhase;
        let phase = self
            .0
            .get()
            .map_err(|e| e.to_string())?
            .preview
            .map(|p| p.phase);
        Ok(StartupUpdate {
            block_store_open: matches!(
                phase,
                Some(UpdatePhase::Checkpointed | UpdatePhase::Applying | UpdatePhase::Recovering)
            ),
            health_required: phase == Some(UpdatePhase::AwaitingHealth),
        })
    }
    /// Invoke only after actual native settings/history startup succeeded; the
    /// backend independently checks opened schemas and signed installed identity.
    pub fn startup_health(&self) -> Result<(), String> {
        self.0.startup_health().map_err(|e| e.to_string())
    }
}
#[tauri::command]
pub async fn update_recovery_ipc(
    app: tauri::AppHandle,
    state: tauri::State<'_, UpdateState>,
    payload: String,
    expected_epoch: u32,
) -> Result<UpdateView, String> {
    let command: UpdateCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        2048,
        "Update request is too large.",
        "Invalid update request.",
    )?;
    let controller = state.0.clone();
    if matches!(command, UpdateCommand::Get {}) {
        return tauri::async_runtime::spawn_blocking(move || {
            controller.get().map_err(|e| e.to_string())
        })
        .await
        .map_err(|_| "Update worker unavailable.")?;
    }
    // Admission precedes asynchronous dispatch. A stale queued worker cannot gain
    // current authority by arriving late. Default backend touches no personal data.
    let started = std::time::Instant::now();
    let cancelling = matches!(command, UpdateCommand::Cancel {});
    let admitted = match controller.admit(expected_epoch, command) {
        Ok(admitted) => admitted,
        Err(error) => {
            record_update(&app, update_outcome(Some(&error)), started);
            return Err(error.to_string());
        }
    };
    let result =
        match tauri::async_runtime::spawn_blocking(move || controller.execute(admitted)).await {
            Ok(result) => result,
            Err(_) => {
                record_update(
                    &app,
                    jargon_domain::diagnostics::DiagnosticOutcome::Failed,
                    started,
                );
                return Err("Update worker unavailable.".into());
            }
        };
    let outcome = if cancelling && result.is_ok() {
        jargon_domain::diagnostics::DiagnosticOutcome::Cancelled
    } else {
        update_outcome(result.as_ref().err())
    };
    record_update(&app, outcome, started);
    if cancelling && result.is_ok() {
        let settings = app.state::<crate::settings::SettingsState>();
        if let Ok(snapshot) = settings.snapshot() {
            if snapshot.persistent {
                let runtime = app.state::<crate::runtime::Runtime>();
                let _ = runtime.initialize_direct(&settings);
                let _ = runtime.initialize_router(&settings);
                let _ = runtime.initialize_anthropic(&settings);
                let _ = runtime.maintain_history(&app);
                if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                    let _ = shell.configure(&snapshot.preferences);
                }
                let _ = app.emit("settings-changed-v1", snapshot);
            }
        }
    }
    result.map_err(|error| error.to_string())
}

fn update_outcome(
    error: Option<&jargon_domain::update_recovery::UpdateError>,
) -> jargon_domain::diagnostics::DiagnosticOutcome {
    use jargon_domain::{diagnostics::DiagnosticOutcome as O, update_recovery::UpdateError as E};
    match error {
        None => O::Succeeded,
        Some(E::Cancelled) => O::Cancelled,
        Some(E::Io | E::DiskFull | E::StoreUnavailable) => O::StorageUnavailable,
        Some(E::RecoveryRequired) => O::Failed,
        Some(_) => O::UpdateRejected,
    }
}
fn record_update(
    app: &tauri::AppHandle,
    outcome: jargon_domain::diagnostics::DiagnosticOutcome,
    started: std::time::Instant,
) {
    crate::runtime::diagnostics::record(
        app,
        jargon_domain::diagnostics::DiagnosticStage::Update,
        outcome,
        started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
    );
}
#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    #[test]
    fn rejected_update_and_storage_failure_never_report_success() {
        use jargon_domain::{
            diagnostics::DiagnosticOutcome as O, update_recovery::UpdateError as E,
        };
        assert_eq!(update_outcome(Some(&E::HashMismatch)), O::UpdateRejected);
        assert_eq!(
            update_outcome(Some(&E::StoreUnavailable)),
            O::StorageUnavailable
        );
        assert_eq!(update_outcome(Some(&E::Cancelled)), O::Cancelled);
        assert_eq!(update_outcome(Some(&E::RecoveryRequired)), O::Failed);
    }
}
