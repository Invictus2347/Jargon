//! Browser authorization keeps codes and keys entirely in native memory.
use super::*;
use jargon_openrouter::pkce::{Attempt, Binding, Cancellation, PkceError};
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BrowserView {
    phase: &'static str,
    account_id: Option<String>,
    error: Option<&'static str>,
}
impl Default for BrowserView {
    fn default() -> Self {
        Self {
            phase: "idle",
            account_id: None,
            error: None,
        }
    }
}
struct Pending {
    operation: u64,
    binding: Binding,
    cancel: Option<Cancellation>,
}
#[derive(Default)]
pub(super) struct BrowserState {
    view: BrowserView,
    pending: Option<Pending>,
}
impl BrowserState {
    pub(super) fn local_removed(&mut self) {
        self.cancel();
        self.view = BrowserView::default();
    }
    pub(super) fn stored(&mut self, account: Option<String>) {
        self.pending = None;
        self.view = BrowserView {
            phase: "connected",
            account_id: account,
            error: None,
        };
    }
    pub(super) fn view(&self) -> &BrowserView {
        &self.view
    }
    pub(super) fn cancel(&mut self) {
        if let Some(pending) = self.pending.take() {
            if let Some(cancel) = pending.cancel {
                cancel.cancel();
            }
            self.view.phase = "cancelled";
            self.view.error = None;
        }
    }
    fn current(&self, operation: u64, binding: &Binding) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.operation == operation && &p.binding == binding)
    }
    fn session_unavailable(&mut self) {
        self.cancel();
        self.view.phase = "error";
        self.view.error = Some("Session unavailable.");
    }
    fn fail(&mut self, error: PkceError) {
        self.cancel();
        self.view.phase = match error {
            PkceError::Expired => "expired",
            PkceError::Cancelled => "cancelled",
            _ => "error",
        };
        self.view.error = Some(match error {
            PkceError::AccountMismatch => "The authorized account did not match this connection. Reconnect with the original account.",
            PkceError::Transport => "The authorization exchange could not be confirmed. Check provider key management before trying again.",
            _ => "The connection was not completed. Start a new attempt when ready.",
        });
    }
}
/// Why a browser connection did not finish: the exchange itself, or a session
/// authority that is no longer available. The second is never a cancellation.
enum BrowserFailure {
    Exchange(PkceError),
    SessionUnavailable,
}
impl From<PkceError> for BrowserFailure {
    fn from(error: PkceError) -> Self {
        Self::Exchange(error)
    }
}
impl From<super::authority::SessionUnavailable> for BrowserFailure {
    fn from(_: super::authority::SessionUnavailable) -> Self {
        Self::SessionUnavailable
    }
}
fn open_browser(url: &str) -> Result<(), PkceError> {
    // URL was constructed by the closed native PKCE adapter, never the renderer.
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(url)
            .status()
            .map_err(|_| PkceError::Listener)?
            .success()
            .then_some(())
            .ok_or(PkceError::Listener)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = url;
        Err(PkceError::Listener)
    }
}
impl Runtime {
    pub(super) fn begin_browser_connection(
        &self,
        app: &tauri::AppHandle,
    ) -> Result<serde_json::Value, String> {
        let (operation, binding) = {
            let mut a = self.authority()?;
            if !self.is_router() {
                return Err("Select OpenRouter before connecting through the browser.".into());
            }
            let mut host = self.router.lock().map_err(|_| "OpenRouter unavailable.")?;
            let saved = host
                .saved
                .as_ref()
                .filter(|s| s.enabled)
                .ok_or("Select the OpenRouter profile first.")?;
            let binding = Binding {
                profile_id: saved.profile.profile_id.clone(),
                generation: a.coordinator.snapshot().generation,
            };
            host.browser.cancel();
            host.operation = host.operation.wrapping_add(1);
            let operation = host.operation;
            host.service
                .as_ref()
                .ok_or("OpenRouter unavailable.")?
                .revoke_consent()
                .map_err(|e| e.to_string())?;
            super::super::api_connections::clear_session(&mut a);
            host.browser.view = BrowserView {
                phase: "waiting",
                account_id: saved_account(&host),
                error: None,
            };
            host.browser.pending = Some(Pending {
                operation,
                binding: binding.clone(),
                cancel: None,
            });
            (operation, binding)
        };
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let outcome = rt
                .complete_browser_connection(&handle, operation, &binding)
                .await;
            match outcome {
                Ok(()) => {}
                Err(BrowserFailure::Exchange(error)) => {
                    if let Ok(_a) = rt.authority() {
                        if let Ok(mut host) = rt.router.lock() {
                            if host.browser.current(operation, &binding) {
                                host.browser.fail(error);
                            }
                        }
                    }
                }
                // The authority is gone, so only the browser view can still say so.
                Err(BrowserFailure::SessionUnavailable) => {
                    if let Ok(mut host) = rt.router.lock() {
                        if host.browser.current(operation, &binding) {
                            host.browser.session_unavailable();
                        }
                    }
                }
            }
            rt.reapply_router_consent();
            rt.publish_router(&handle);
        });
        self.publish(app);
        self.publish_router(app);
        self.router_status()
    }
    async fn complete_browser_connection(
        &self,
        app: &tauri::AppHandle,
        operation: u64,
        binding: &Binding,
    ) -> Result<(), BrowserFailure> {
        let attempt = Attempt::bind(binding.profile_id.clone(), binding.generation).await?;
        {
            let a = self.authority()?;
            let mut host = self.router.lock().map_err(|_| PkceError::Cancelled)?;
            if a.coordinator.snapshot().generation != binding.generation
                || !self.is_router()
                || !host.browser.current(operation, binding)
            {
                return Err(PkceError::Cancelled.into());
            }
            host.browser
                .pending
                .as_mut()
                .ok_or(PkceError::Cancelled)?
                .cancel = Some(attempt.cancellation_handle());
            open_browser(attempt.authorization_url())?;
        }
        let provisioned = attempt.wait().await?;
        let account = provisioned.user_id().map(str::to_owned);
        let _reservation = self
            .reserve_maintenance()
            .map_err(|_| PkceError::Cancelled)?;
        let prepared = {
            let a = self.authority()?;
            let mut host = self.router.lock().map_err(|_| PkceError::Cancelled)?;
            if a.coordinator.snapshot().generation != binding.generation
                || !self.is_router()
                || !host.browser.current(operation, binding)
            {
                return Err(PkceError::Cancelled.into());
            }
            let saved = host
                .saved
                .as_ref()
                .filter(|s| s.enabled && s.profile.profile_id == binding.profile_id)
                .ok_or(PkceError::Cancelled)?;
            let key = provisioned.into_key(binding, saved.account_id.as_deref())?;
            let saved = host.saved.as_mut().ok_or(PkceError::Cancelled)?;
            saved
                .stage_credentials(|pending| {
                    persist(&app.state::<crate::settings::SettingsState>(), pending)
                })
                .map_err(|_| PkceError::Response)?;
            host.service
                .as_ref()
                .ok_or(PkceError::Cancelled)?
                .prepare_set_key(key)
                .map_err(|_| PkceError::Cancelled)?
        };
        tauri::async_runtime::spawn_blocking(move || prepared.execute())
            .await
            .map_err(|_| PkceError::Response)?
            .map_err(|_| PkceError::Response)?;
        {
            let a = self.authority()?;
            let mut host = self.router.lock().map_err(|_| PkceError::Cancelled)?;
            if a.coordinator.snapshot().generation != binding.generation
                || !self.is_router()
                || !host.browser.current(operation, binding)
            {
                return Err(PkceError::Cancelled.into());
            }
            let saved = host.saved.as_mut().ok_or(PkceError::Cancelled)?;
            saved
                .finish_credentials(account.clone(), true, |committed| {
                    persist(&app.state::<crate::settings::SettingsState>(), committed)
                })
                .map_err(|_| PkceError::Response)?;
            host.browser.pending = None;
            host.browser.view = BrowserView {
                phase: "connected",
                account_id: account,
                error: None,
            };
        }
        Ok(())
    }
}
fn saved_account(host: &RouterHost) -> Option<String> {
    host.saved.as_ref().and_then(|s| s.account_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unavailable_session_is_an_error_not_a_cancellation() {
        let binding = Binding {
            profile_id: "p".into(),
            generation: 3,
        };
        assert!(matches!(
            BrowserFailure::from(super::super::authority::SessionUnavailable),
            BrowserFailure::SessionUnavailable
        ));
        let mut state = BrowserState {
            pending: Some(Pending {
                operation: 7,
                binding,
                cancel: None,
            }),
            ..BrowserState::default()
        };
        state.session_unavailable();
        assert!(state.pending.is_none());
        assert_eq!(state.view.phase, "error");
        assert_eq!(state.view.error, Some("Session unavailable."));
    }
    #[test]
    fn queued_attempt_needs_exact_operation_profile_and_generation() {
        let binding = Binding {
            profile_id: "p".into(),
            generation: 3,
        };
        let mut state = BrowserState {
            pending: Some(Pending {
                operation: 7,
                binding: binding.clone(),
                cancel: None,
            }),
            ..BrowserState::default()
        };
        assert!(state.current(7, &binding));
        assert!(!state.current(8, &binding));
        assert!(!state.current(
            7,
            &Binding {
                profile_id: "other".into(),
                generation: 3
            }
        ));
        assert!(!state.current(
            7,
            &Binding {
                profile_id: "p".into(),
                generation: 4
            }
        ));
        state.cancel();
        assert!(!state.current(7, &binding));
        assert_eq!(state.view.phase, "cancelled");
    }
}
