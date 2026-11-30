//! Explicit router profile selection and Keychain operations. No passive credential reads.
#[path = "router_pkce.rs"]
mod browser;
use super::api_connections::{
    clear_session, connection_test_error, grant_for, load_profile, save_profile, Change,
    ConnectionHost, Kind, Outcome, Step,
};
use super::*;
use jargon_openrouter::{
    ApiKey, ConsentGrant, DataClass, OpenRouterProfile, OpenRouterService, Profile,
};
use std::collections::BTreeSet;
use std::sync::{atomic::Ordering, MutexGuard};
/// The saved OpenRouter profile. The vault only stores records under UUID ids.
pub(super) const DOCUMENT: &str = "45869d9c-7445-453e-a04c-922f0c9f8d4f";
const ROUTE: u8 = 3;
const UNAVAILABLE: &str = "OpenRouter connection unavailable.";
const SELECT_FIRST: &str = "Select the OpenRouter profile first.";
const PROFILE_UNAVAILABLE: &str = "Router profile unavailable.";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedRouter {
    profile: Profile,
    enabled: bool,
    route: OpenRouterProfile,
    #[serde(default)]
    account_id: Option<String>,
    #[serde(default)]
    browser_provisioned: bool,
    #[serde(default)]
    credential_pending: bool,
    /// The text classes the user allowed to be sent. A standing choice: it survives restarts
    /// and route switches, ends when the user revokes it, and resets when the key changes.
    #[serde(default)]
    consent: Option<BTreeSet<DataClass>>,
}
/// The grant that brings back a saved consent, or `None` when nothing should be granted.
fn standing_grant(
    saved: &SavedRouter,
    selected: bool,
    snapshot: &jargon_direct_api::Snapshot<Option<jargon_direct_api::RouteDisclosure>>,
) -> Option<ConsentGrant> {
    let classes = saved.consent.clone()?;
    if !saved.enabled
        || saved.credential_pending
        || !selected
        || !snapshot.credential_stored
        || snapshot.credential_deletion_pending
        || snapshot.consent.is_some()
        || snapshot.in_flight
    {
        return None;
    }
    grant_for(snapshot, classes)
}
impl SavedRouter {
    fn stage_credentials(
        &mut self,
        save: impl FnOnce(&Self) -> Result<(), String>,
    ) -> Result<(), String> {
        self.credential_pending = true;
        // A different key is a different connection: the old consent does not carry over.
        self.consent = None;
        save(self)
    }
    fn finish_credentials(
        &mut self,
        account: Option<String>,
        browser: bool,
        save: impl FnOnce(&Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut committed = self.clone();
        committed.account_id = account;
        committed.browser_provisioned = browser;
        committed.credential_pending = false;
        save(&committed)?;
        *self = committed;
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct RouterHost {
    initialized: bool,
    saved: Option<SavedRouter>,
    service: Option<OpenRouterService>,
    error: Option<jargon_direct_api::Error>,
    reapply_error: Option<jargon_direct_api::Error>,
    operation: u64,
    browser: browser::BrowserState,
}
impl super::api_connections::StandingConsent for RouterHost {
    type Service = OpenRouterService;
    type Error = jargon_direct_api::Error;
    fn standing_service(&self) -> Option<(OpenRouterService, bool)> {
        let saved = self.saved.as_ref()?;
        (saved.enabled && saved.consent.is_some())
            .then(|| Some((self.service.clone()?, !saved.credential_pending)))?
    }
    fn same_service(a: &OpenRouterService, b: &OpenRouterService) -> bool {
        a.same_instance(b)
    }
    fn sync_presence(service: &OpenRouterService) -> jargon_direct_api::Result<()> {
        if !service.snapshot()?.connection.credential_stored {
            service.sync_credential_presence()?;
        }
        Ok(())
    }
    fn grant(&self, service: &OpenRouterService) -> jargon_direct_api::Result<()> {
        let snapshot = service.snapshot()?.connection;
        match self
            .saved
            .as_ref()
            .and_then(|saved| standing_grant(saved, true, &snapshot))
        {
            Some(grant) => service.grant_consent(grant),
            None => Ok(()),
        }
    }
    fn reapply_error(&mut self) -> &mut Option<jargon_direct_api::Error> {
        &mut self.reapply_error
    }
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RouterCommand {
    Status {},
    ConnectBrowser {},
    CancelBrowser {},
    CheckRoute {},
    Select {},
    SetKey {
        key: String,
    },
    RestoreKey {},
    GrantConsent {
        classes: BTreeSet<DataClass>,
    },
    RevokeConsent {},
    Disconnect {},
    Cancel {},
    /// One tiny real request with the stored key and the pinned OpenAI-only route.
    TestConnection {},
}
fn persist(settings: &crate::settings::SettingsState, saved: &SavedRouter) -> Result<(), String> {
    save_profile(
        settings,
        DOCUMENT,
        saved,
        "Could not encode connection metadata.",
    )
}
impl Runtime {
    pub(super) fn router_uses_browser_key(&self) -> bool {
        self.router.lock().ok().is_some_and(|host| {
            host.saved
                .as_ref()
                .is_some_and(|saved| saved.browser_provisioned)
        })
    }
    pub(super) fn is_router(&self) -> bool {
        self.rewrite_route.load(Ordering::Acquire) == ROUTE
    }
    fn router_host(&self) -> Result<MutexGuard<'_, RouterHost>, String> {
        self.router.lock().map_err(|_| UNAVAILABLE.into())
    }
    /// Brings back the consent the user saved for this key. Runs after a restart, a route
    /// switch or a privacy purge and before a rewrite, never on a status read. A key still
    /// being provisioned is not looked up.
    pub(super) fn reapply_router_consent(&self) {
        if self.is_router() {
            super::api_connections::reapply_standing_consent(&*self.router);
        }
    }
    pub(super) fn router_service(&self) -> Result<OpenRouterService, String> {
        self.router_host()?
            .service
            .clone()
            .ok_or_else(|| SELECT_FIRST.into())
    }
    pub(super) fn cancel_router_authority(&self) -> Result<(), String> {
        let mut host = self.router_host()?;
        host.browser.cancel();
        host.operation = host.operation.wrapping_add(1);
        if let Some(service) = &host.service {
            service.revoke_consent().map_err(|e| e.to_string())?;
        }
        drop(host);
        self.reapply_router_consent();
        Ok(())
    }
    /// Caller owns native authority. Route changes revoke consent but do not delete keys.
    pub(super) fn deactivate_router(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        let mut host = self.router_host()?;
        host.browser.cancel();
        host.operation = host.operation.wrapping_add(1);
        if let Some(service) = &host.service {
            service.revoke_consent().map_err(|e| e.to_string())?;
        }
        if let Some(saved) = host.saved.as_mut() {
            saved.enabled = false;
            persist(settings, saved)?;
        }
        // Another route is taking over: an Anthropic or ChatGPT choice must not come back.
        super::route_persist::forget_agent_routes(settings)?;
        Ok(())
    }
    pub(crate) fn initialize_router(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        {
            let _authority = self.authority()?;
            let mut host = self.router_host()?;
            if host.initialized {
                return Ok(());
            }
            self.load_router(settings, &mut host)?;
        }
        self.reapply_router_consent();
        Ok(())
    }
    fn load_router(
        &self,
        settings: &crate::settings::SettingsState,
        host: &mut RouterHost,
    ) -> Result<(), String> {
        let saved: Option<SavedRouter> =
            load_profile(settings, DOCUMENT, "Saved router profile is unreadable.")?;
        if let Some(saved) = saved {
            let service = OpenRouterService::new(saved.profile.clone(), saved.route.clone())
                .map_err(|e| e.to_string())?;
            if saved.enabled {
                self.rewrite_route.store(ROUTE, Ordering::Release);
                // A key saved in an earlier run is ready without a click (presence only,
                // no Keychain prompt) unless a credential change was interrupted.
                if !saved.credential_pending {
                    match service.sync_credential_presence() {
                        Ok(true) if saved.browser_provisioned => {
                            host.browser.stored(saved.account_id.clone())
                        }
                        Ok(_) => {}
                        Err(error) => host.error = Some(error),
                    }
                }
            }
            host.service = Some(service);
            host.saved = Some(saved);
        }
        host.initialized = true;
        Ok(())
    }
    pub(crate) fn refresh_router_metadata(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        {
            let mut authority = self.authority()?;
            clear_session(&mut authority);
            let mut host = self.router_host()?;
            if let Some(service) = &host.service {
                service.revoke_consent().map_err(|e| e.to_string())?;
            }
            host.browser.cancel();
            *host = RouterHost::default();
        }
        self.initialize_router(settings)
    }
    /// A read of in-memory state only: no consent change and no Keychain access.
    pub(super) fn router_status(&self) -> Result<serde_json::Value, String> {
        let host = self.router_host()?;
        let snapshot = host
            .service
            .as_ref()
            .map(OpenRouterService::snapshot)
            .transpose()
            .map_err(|e| e.to_string())?;
        Ok(serde_json::json!({
            "snapshot": snapshot,
            "enabled": host.saved.as_ref().is_some_and(|saved| saved.enabled),
            "selected": self.is_router(),
            "profileAvailable": host.saved.is_some(),
            "error": host.error.as_ref().or(host.reapply_error.as_ref()),
            "browserConnection": host.browser.view(),
        }))
    }
    pub(super) fn publish_router(&self, app: &tauri::AppHandle) {
        if let Ok(status) = self.router_status() {
            let _ = app.emit_to("main", "router-status-v1", status);
        }
        self.publish_bundled(app);
    }
}
#[tauri::command]
pub async fn router_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let payload = zeroize::Zeroizing::new(payload);
    let command: RouterCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        8192,
        "OpenRouter command is too large.",
        "Unsupported router API command.",
    )?;
    let rt = app.state::<Runtime>().inner().clone();
    let settings = app.state::<crate::settings::SettingsState>();
    rt.initialize_router(&settings)?;
    let change = Change {
        app: &app,
        runtime: &rt,
        settings: &settings,
    };
    match command {
        RouterCommand::Status {} => rt.router_status(),
        RouterCommand::TestConnection {} => test_connection(&rt).await,
        RouterCommand::ConnectBrowser {} => rt.begin_browser_connection(&app),
        RouterCommand::CheckRoute {} => check_route(&rt).await,
        RouterCommand::Select {} => change.run(Kind::Routine, select).await,
        RouterCommand::SetKey { key } => {
            change
                .run(Kind::Routine, |step: &mut RouterStep<'_>| {
                    set_key(step, key)
                })
                .await
        }
        RouterCommand::RestoreKey {} => change.run(Kind::Routine, restore_key).await,
        RouterCommand::GrantConsent { classes } => {
            change
                .run(Kind::Routine, |step: &mut RouterStep<'_>| {
                    grant_consent(step, classes)
                })
                .await
        }
        RouterCommand::RevokeConsent {} => change.run(Kind::Urgent, revoke_consent).await,
        RouterCommand::Disconnect {} => {
            super::diagnostics::cancel_preview(&app);
            change.run(Kind::Disconnect, disconnect).await
        }
        RouterCommand::Cancel {} => change.run(Kind::Urgent, cancel).await,
        RouterCommand::CancelBrowser {} => change.run(Kind::Urgent, cancel_browser).await,
    }
}

async fn test_connection(rt: &Runtime) -> Result<serde_json::Value, String> {
    // Reachable only with a stored key; nothing is sent otherwise.
    let report = rt
        .router_service()?
        .test_connection()
        .await
        .map_err(|e| connection_test_error(e, |e| e.to_string()))?;
    serde_json::to_value(report).map_err(|_| "Could not encode the result.".into())
}

/// Fetches the route's public metadata again. A command that ran meanwhile wins.
async fn check_route(rt: &Runtime) -> Result<serde_json::Value, String> {
    let reservation = rt.reserve_maintenance()?;
    let service = rt.router_service()?;
    let operation = rt
        .router
        .lock()
        .map_err(|_| "OpenRouter unavailable.")?
        .operation;
    let result = service
        .check_route(jargon_sync::CancellationToken::new())
        .await;
    let authority = rt.authority()?;
    authority
        .coordinator
        .commit_if_generation(reservation.generation(), || {
            {
                let mut host = rt.router.lock().map_err(|_| "OpenRouter unavailable.")?;
                if host.operation != operation {
                    return Err("The route check was cancelled by a newer operation.".into());
                }
                host.error = result.as_ref().err().cloned();
            }
            result.map_err(|e| e.to_string())?;
            rt.router_status()
        })
}

type RouterStep<'a> = Step<'a, RouterHost>;
type RouterOutcome = Outcome<RouterHost>;
impl ConnectionHost for RouterHost {
    type Protocol = jargon_direct_api::OpenAi;
    fn lock(runtime: &Runtime) -> Result<MutexGuard<'_, Self>, String> {
        runtime.router_host()
    }
    /// Also ends a browser connection still waiting: every command supersedes it.
    fn begin(&mut self) -> bool {
        self.browser.cancel();
        self.operation = self.operation.wrapping_add(1);
        self.service
            .as_ref()
            .and_then(|s| s.snapshot().ok())
            .is_some_and(|s| s.connection.in_flight)
    }
    fn operation(&self) -> u64 {
        self.operation
    }
    fn record(&mut self, error: Option<jargon_direct_api::Error>) {
        self.error = error;
    }
    fn describe(error: jargon_direct_api::Error) -> String {
        error.to_string()
    }
    fn publish(runtime: &Runtime, app: &tauri::AppHandle) {
        runtime.publish_router(app);
    }
    fn reapply(runtime: &Runtime) {
        runtime.reapply_router_consent();
    }
    fn status(runtime: &Runtime) -> Result<serde_json::Value, String> {
        runtime.router_status()
    }
}
impl RouterStep<'_> {
    /// Revoking, or changing or removing the key, ends the saved consent.
    fn end_saved_consent(&mut self) -> Result<(), String> {
        if let Some(saved) = self.host.saved.as_mut() {
            if saved.consent.take().is_some() {
                persist(self.settings, saved)?;
            }
        }
        Ok(())
    }
    fn service(&self) -> Result<OpenRouterService, String> {
        self.host.service.clone().ok_or_else(|| SELECT_FIRST.into())
    }
    /// The service, with any live consent revoked: every change asks for consent again.
    fn revoked(&self) -> Result<OpenRouterService, String> {
        let service = self.service()?;
        service.revoke_consent().map_err(|e| e.to_string())?;
        Ok(service)
    }
    fn require_selected(&self) -> Result<(), String> {
        if self.runtime.is_router() && self.host.saved.as_ref().is_some_and(|s| s.enabled) {
            Ok(())
        } else {
            Err("Explicitly select this router profile before using it.".into())
        }
    }
    fn require_settled_key(&self) -> Result<(), String> {
        if self
            .host
            .saved
            .as_ref()
            .is_some_and(|s| s.credential_pending)
        {
            Err("An interrupted credential change needs explicit reconnection before this profile can be used.".into())
        } else {
            Ok(())
        }
    }
}

fn select(step: &mut RouterStep<'_>) -> Result<RouterOutcome, String> {
    let previous = step.host.saved.as_ref();
    let saved = SavedRouter {
        profile: previous.map_or_else(
            || Profile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: jargon_direct_api::PROFILE_REVISION,
            },
            |s| s.profile.clone(),
        ),
        enabled: true,
        route: OpenRouterProfile::openai_only(),
        account_id: previous.and_then(|s| s.account_id.clone()),
        browser_provisioned: previous.is_some_and(|s| s.browser_provisioned),
        credential_pending: previous.is_some_and(|s| s.credential_pending),
        consent: previous.and_then(|s| s.consent.clone()),
    };
    let runtime = step.runtime;
    runtime.deactivate_direct(step.settings)?;
    persist(step.settings, &saved)?;
    if step.host.service.is_none() {
        step.host.service = Some(
            OpenRouterService::new(saved.profile.clone(), saved.route.clone())
                .map_err(|e| e.to_string())?,
        );
    }
    step.host.saved = Some(saved);
    runtime
        .local_endpoint
        .disconnect()
        .map_err(|e| e.to_string())?;
    runtime.release_bundled()?;
    runtime.rewrite_route.store(ROUTE, Ordering::Release);
    step.revoked()?;
    Ok(Outcome::done())
}

fn set_key(step: &mut RouterStep<'_>, key: String) -> Result<RouterOutcome, String> {
    step.end_saved_consent()?;
    let service = step.revoked()?;
    step.require_selected()?;
    let saved = step.host.saved.as_mut().ok_or(PROFILE_UNAVAILABLE)?;
    saved.stage_credentials(|pending| persist(step.settings, pending))?;
    let operation = service
        .prepare_set_key(ApiKey::new(key).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    Ok(Outcome {
        operation: Some(operation),
        finish: Some(|host, settings| {
            if let Some(saved) = host.saved.as_mut() {
                saved.finish_credentials(None, false, |committed| persist(settings, committed))?;
            }
            host.browser.local_removed();
            Ok(())
        }),
        persistence: Ok(()),
    })
}

fn restore_key(step: &mut RouterStep<'_>) -> Result<RouterOutcome, String> {
    let service = step.revoked()?;
    step.require_selected()?;
    step.require_settled_key()?;
    let operation = service.prepare_restore_key().map_err(|e| e.to_string())?;
    Ok(Outcome {
        operation: Some(operation),
        finish: Some(|host, _| {
            if host.saved.as_ref().is_some_and(|s| s.browser_provisioned) {
                let account = host.saved.as_ref().and_then(|s| s.account_id.clone());
                host.browser.stored(account);
            }
            Ok(())
        }),
        persistence: Ok(()),
    })
}

fn grant_consent(
    step: &mut RouterStep<'_>,
    classes: BTreeSet<DataClass>,
) -> Result<RouterOutcome, String> {
    let service = step.revoked()?;
    step.require_selected()?;
    step.require_settled_key()?;
    let snapshot = service.snapshot().map_err(|e| e.to_string())?.connection;
    let grant = grant_for(&snapshot, classes.clone()).ok_or("Consent revision exhausted.")?;
    service.grant_consent(grant).map_err(|e| e.to_string())?;
    if let Some(saved) = step.host.saved.as_mut() {
        saved.consent = Some(classes);
        persist(step.settings, saved)?;
    }
    Ok(Outcome::done())
}

fn revoke_consent(step: &mut RouterStep<'_>) -> Result<RouterOutcome, String> {
    step.end_saved_consent()?;
    step.revoked()?;
    Ok(Outcome::done())
}

fn disconnect(step: &mut RouterStep<'_>) -> Result<RouterOutcome, String> {
    step.end_saved_consent()?;
    let service = step.revoked()?;
    let saved = step.host.saved.as_mut().ok_or(PROFILE_UNAVAILABLE)?;
    saved.enabled = false;
    let persistence = persist(step.settings, saved);
    let operation = service.prepare_disconnect().map_err(|e| e.to_string())?;
    Ok(Outcome {
        operation: Some(operation),
        persistence,
        finish: Some(|host, _| {
            host.browser.local_removed();
            Ok(())
        }),
    })
}

fn cancel(step: &mut RouterStep<'_>) -> Result<RouterOutcome, String> {
    step.service()?
        .cancel_current()
        .map_err(|e| e.to_string())?;
    Ok(Outcome::done())
}

/// The browser flow was already cancelled when the host was taken; consent ends with it.
fn cancel_browser(step: &mut RouterStep<'_>) -> Result<RouterOutcome, String> {
    step.revoked()?;
    Ok(Outcome::done())
}

#[cfg(test)]
mod credential_recovery_tests {
    use super::*;
    fn profile() -> SavedRouter {
        SavedRouter {
            profile: Profile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: 1,
            },
            enabled: true,
            route: OpenRouterProfile::openai_only(),
            account_id: Some("account-a".into()),
            browser_provisioned: true,
            credential_pending: false,
            consent: None,
        }
    }
    #[test]
    fn incomplete_write_survives_restart_and_final_save_failure() {
        let mut profile = profile();
        let mut durable = Vec::new();
        profile
            .stage_credentials(|p| {
                durable = serde_json::to_vec(p).unwrap();
                Ok(())
            })
            .unwrap();
        let restored: SavedRouter = serde_json::from_slice(&durable).unwrap();
        assert!(restored.credential_pending);
        assert!(profile
            .finish_credentials(
                Some("account-b".into()),
                true,
                |_| Err("disk failed".into())
            )
            .is_err());
        assert!(profile.credential_pending);
        assert_eq!(profile.account_id.as_deref(), Some("account-a"));
        profile.finish_credentials(None, false, |_| Ok(())).unwrap();
        assert!(
            !profile.credential_pending
                && !profile.browser_provisioned
                && profile.account_id.is_none()
        );
    }
    #[test]
    fn staging_failure_prevents_the_key_writer() {
        let mut profile = profile();
        let mut writes = 0;
        let result = profile
            .stage_credentials(|_| Err("disk failed".into()))
            .map(|()| {
                writes += 1;
            });
        assert!(result.is_err());
        assert_eq!(writes, 0);
        assert!(profile.credential_pending);
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn classes() -> BTreeSet<DataClass> {
        BTreeSet::from([DataClass::Request, DataClass::Preferences])
    }

    fn saved() -> SavedRouter {
        SavedRouter {
            profile: Profile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: 1,
            },
            enabled: true,
            route: OpenRouterProfile::openai_only(),
            account_id: None,
            browser_provisioned: false,
            credential_pending: false,
            consent: Some(classes()),
        }
    }

    fn snapshot() -> jargon_direct_api::Snapshot<Option<jargon_direct_api::RouteDisclosure>> {
        jargon_direct_api::Snapshot {
            profile_id: uuid::Uuid::new_v4().to_string(),
            origin: jargon_direct_api::OPENROUTER_ORIGIN.into(),
            model: jargon_direct_api::OPENROUTER_MODEL.into(),
            credential_stored: true,
            credential_deletion_pending: false,
            consent_revision: 7,
            consent: None,
            in_flight: false,
            provider_response_observed: false,
            route_disclosure: None,
        }
    }

    #[test]
    fn a_saved_consent_is_granted_again_with_the_same_classes() {
        let grant = standing_grant(&saved(), true, &snapshot()).unwrap();
        assert_eq!(grant.classes, classes());
        assert_eq!(grant.revision, 8);
        assert_eq!(grant.origin, jargon_direct_api::OPENROUTER_ORIGIN);
    }

    #[test]
    fn nothing_is_granted_while_a_key_change_is_unfinished_or_without_a_key() {
        let mut pending = saved();
        pending.credential_pending = true;
        assert!(standing_grant(&pending, true, &snapshot()).is_none());
        let mut no_key = snapshot();
        no_key.credential_stored = false;
        assert!(standing_grant(&saved(), true, &no_key).is_none());
        assert!(standing_grant(&saved(), false, &snapshot()).is_none());
    }

    /// Changing the key (typed, or provisioned through the browser) ends the saved consent.
    #[test]
    fn staging_a_new_key_clears_the_saved_consent() {
        let mut profile = saved();
        let mut durable = None;
        profile
            .stage_credentials(|p| {
                durable = Some(p.consent.clone());
                Ok(())
            })
            .unwrap();
        assert_eq!(durable, Some(None), "the cleared consent is what is saved");
        assert!(profile.consent.is_none());
    }
}
