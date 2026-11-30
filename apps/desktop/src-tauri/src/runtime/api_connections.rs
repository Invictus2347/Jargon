//! What the API-key connections (OpenAI direct, OpenRouter and Anthropic) share in the host.
//!
//! OpenAI direct and Anthropic run on one host, [`ApiKeyHost`], driven by one command handler
//! per IPC command; an [`ApiKeyRoute`] names everything that differs between them. OpenRouter
//! keeps its own host (browser provisioning and staged key changes) and shares the helpers.
use super::{Authority, Runtime, RuntimeReservation};
use crate::settings::SettingsState;
use jargon_direct_api::{
    ApiKey, ConnectionTest, ConsentGrant, CredentialOperation, DataClass, Error, ErrorCode,
    Protocol, Service, Snapshot, PROFILE_REVISION,
};
use jargon_vault::{DocumentChange, DocumentKind};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    future::Future,
    sync::{atomic::Ordering, Arc, Mutex, MutexGuard},
};
use tauri::{Emitter, Manager};

impl Runtime {
    /// Sends every API connection's current state to the window, after something outside the
    /// panes (a settings restore) rebuilt them.
    pub(crate) fn publish_api_connections(&self, app: &tauri::AppHandle) {
        self.publish_direct(app);
        self.publish_router(app);
        self.publish_anthropic(app);
    }
}

/// Ends everything a connection change could leave stale: a draft's rewrite, its captured
/// context and any prepared request.
pub(super) fn clear_session(authority: &mut Authority) {
    authority.composition.clear();
    authority.model_failure = None;
    authority.invalidate_screenshot();
    authority.invalidate_reply();
    authority.selection.clear();
    authority.window.clear();
    authority.invocation.revoke();
    authority.preparation.clear();
}

/// The error a command reports when a newer one replaced it, or when it interrupted a request
/// that may already have reached the provider.
pub(super) fn cancelled(request_may_have_been_received: bool) -> Error {
    Error {
        code: ErrorCode::Cancelled,
        request_may_have_been_received,
        usage_may_have_been_charged: request_may_have_been_received,
    }
}

/// What the user reads when a connection test could not even be sent.
pub(super) fn connection_test_error(error: Error, describe: fn(Error) -> String) -> String {
    match error.code {
        ErrorCode::Disconnected => {
            "No key is loaded. Connect a key, or choose Use saved key, then test again.".into()
        }
        ErrorCode::Cancelled => "The test was cancelled.".into(),
        ErrorCode::KeychainLockedOrDenied => {
            "Keychain access was denied, so the key could not be read.".into()
        }
        _ => describe(error),
    }
}

/// Saves a connection profile document over whatever revision is stored.
pub(super) fn save_profile(
    settings: &SettingsState,
    document: &str,
    value: &impl Serialize,
    unencodable: &str,
) -> Result<(), String> {
    settings.with_vault(|vault| {
        let old = vault
            .get_document(DocumentKind::ConnectionProfile, document)
            .map_err(|error| error.to_string())?;
        vault
            .apply_documents(&[DocumentChange::Put {
                kind: DocumentKind::ConnectionProfile,
                id: document.into(),
                expected_revision: old.map(|document| document.revision),
                schema_version: 1,
                value: serde_json::to_value(value).map_err(|_| unencodable.to_owned())?,
            }])
            .map(|_| ())
            .map_err(|error| error.to_string())
    })
}

/// Reads a saved connection profile document, if there is one.
pub(super) fn load_profile<T: DeserializeOwned>(
    settings: &SettingsState,
    document: &str,
    unreadable: &str,
) -> Result<Option<T>, String> {
    settings.with_vault(|vault| {
        vault
            .get_document(DocumentKind::ConnectionProfile, document)
            .map_err(|error| error.to_string())?
            .map(|document| {
                serde_json::from_value::<T>(document.value).map_err(|_| unreadable.to_owned())
            })
            .transpose()
    })
}

/// The grant for `classes` on the connection a snapshot describes, one revision past its last.
pub(super) fn grant_for<D>(
    snapshot: &Snapshot<D>,
    classes: BTreeSet<DataClass>,
) -> Option<ConsentGrant> {
    Some(ConsentGrant {
        revision: snapshot.consent_revision.checked_add(1)?,
        profile_id: snapshot.profile_id.clone(),
        profile_revision: PROFILE_REVISION,
        origin: snapshot.origin.clone(),
        model: snapshot.model.clone(),
        classes,
    })
}

/// A connection host whose saved profile can hold a standing consent for its service.
pub(super) trait StandingConsent {
    type Service: Clone;
    type Error;
    /// The service, when the saved profile is enabled and holds a consent, and whether the
    /// Keychain may be asked if a key exists.
    fn standing_service(&self) -> Option<(Self::Service, bool)>;
    fn same_service(a: &Self::Service, b: &Self::Service) -> bool;
    /// Learns from the Keychain whether a key exists, when the service does not know yet.
    fn sync_presence(service: &Self::Service) -> Result<(), Self::Error>;
    /// Grants the saved consent to the service, when it does not hold one already.
    fn grant(&self, service: &Self::Service) -> Result<(), Self::Error>;
    /// Where a failed re-apply is shown, apart from a rewrite's own error.
    fn reapply_error(&mut self) -> &mut Option<Self::Error>;
}

/// Brings back the consent the user saved, so it is not asked for again after a restart, a
/// route switch or a privacy purge. The Keychain can block or prompt, so it is asked with the
/// host lock released; the lock is then taken again and consent is granted only if the saved
/// consent and the service are still the ones it started with. Losing that race is not an
/// error: whatever changed them decides consent. A success clears an earlier re-apply error.
pub(super) fn reapply_standing_consent<H: StandingConsent>(host: &Mutex<H>) {
    let Some((service, ask_keychain)) = host.lock().ok().and_then(|host| host.standing_service())
    else {
        return;
    };
    let synced = if ask_keychain {
        H::sync_presence(&service)
    } else {
        Ok(())
    };
    let Ok(mut host) = host.lock() else {
        return;
    };
    let result = synced.and_then(|()| match host.standing_service() {
        Some((current, _)) if H::same_service(&current, &service) => host.grant(&service),
        _ => Ok(()),
    });
    *host.reapply_error() = result.err();
}

/// How a selected route comes back on the next launch.
#[derive(PartialEq, Eq)]
pub(super) enum Remembered {
    /// Whenever its saved profile is enabled.
    ByProfile,
    /// Only when it was the last route chosen (see `route_persist`). Selecting it records the
    /// choice, and disconnecting or rebuilding it leaves no route selected.
    ByLastChoice,
}

/// Everything one API-key route does differently on the shared host.
pub(super) trait ApiKeyRoute: Sized + Send + 'static {
    type Protocol: Protocol;
    type Profile: Clone + Serialize + DeserializeOwned + Send;
    /// A saved consent: the classes, and whatever else must still match to grant them again.
    type Consent: Clone + Serialize + DeserializeOwned + Send;
    /// This route's value in `Runtime::rewrite_route`.
    const ROUTE: u8;
    /// The saved profile's vault record: a fixed UUID, the only kind of id the vault stores.
    const DOCUMENT: &'static str;
    const EVENT: &'static str;
    /// A route remembered by last choice is also configured only while selected: it refuses
    /// every command but select and a model pick while another route is selected.
    const REMEMBERED: Remembered;
    /// The model an unpicked profile uses, shown in the status. A route with one takes the
    /// account's model list and a model pick.
    const DEFAULT_MODEL: Option<&'static str>;
    const UNAVAILABLE: &'static str;
    const SELECT_FIRST: &'static str;
    const SELECT_EXPLICITLY: &'static str;
    const PROFILE_UNAVAILABLE: &'static str;
    const UNREADABLE: &'static str;
    const UNENCODABLE: &'static str;
    const TOO_LARGE: &'static str;
    const UNSUPPORTED: &'static str;

    fn host(runtime: &Runtime) -> &Arc<Mutex<ApiKeyHost<Self>>>;
    fn new_profile() -> Self::Profile;
    fn connect(
        runtime: &Runtime,
        settings: &SettingsState,
        profile: Self::Profile,
    ) -> Result<Service<Self::Protocol>, String>;
    /// A service error as the user reads it.
    fn describe(error: Error) -> String;
    /// The saved classes, when they still apply to the connected `model`.
    fn standing_classes<'a>(
        consent: &'a Self::Consent,
        model: &str,
    ) -> Option<&'a BTreeSet<DataClass>>;
    fn consent(model: String, classes: BTreeSet<DataClass>) -> Self::Consent;
    /// Turns off the other routes this one replaces when selected.
    fn deactivate_others(runtime: &Runtime, settings: &SettingsState) -> Result<(), String>;
    /// Runs after the status is sent, for state that depends on this route.
    fn published(_runtime: &Runtime, _app: &tauri::AppHandle) {}
    fn test(
        service: &Service<Self::Protocol>,
    ) -> impl Future<Output = jargon_direct_api::Result<ConnectionTest>> + Send + '_;
    fn list_models(
        _service: &Service<Self::Protocol>,
    ) -> impl Future<Output = Result<serde_json::Value, String>> + Send + '_ {
        std::future::ready(Err(Self::UNSUPPORTED.into()))
    }
    /// Switches the service to `model` and records the pick in the profile.
    fn pick_model(
        _service: &Service<Self::Protocol>,
        _model: &str,
        _profile: Option<&mut Self::Profile>,
    ) -> Result<(), String> {
        Err(Self::UNSUPPORTED.into())
    }
}

/// The profile a route saves.
#[derive(Clone, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(deserialize = "P: Deserialize<'de>, C: Deserialize<'de>")
)]
pub(super) struct Saved<P, C> {
    pub(super) profile: P,
    pub(super) enabled: bool,
    /// What the user allowed to be sent. A standing choice: it survives restarts and route
    /// switches, ends when the user revokes it, and resets when the key changes.
    #[serde(default)]
    pub(super) consent: Option<C>,
}
pub(super) type SavedProfile<R> = Saved<<R as ApiKeyRoute>::Profile, <R as ApiKeyRoute>::Consent>;

pub(super) struct ApiKeyHost<R: ApiKeyRoute> {
    pub(super) initialized: bool,
    pub(super) saved: Option<SavedProfile<R>>,
    pub(super) service: Option<Service<R::Protocol>>,
    pub(super) error: Option<Error>,
    pub(super) reapply_error: Option<Error>,
    /// Bumped by every command, so a credential operation that finishes after a newer
    /// command reports itself cancelled instead of overwriting that command's state.
    pub(super) operation: u64,
}
impl<R: ApiKeyRoute> Default for ApiKeyHost<R> {
    fn default() -> Self {
        Self {
            initialized: false,
            saved: None,
            service: None,
            error: None,
            reapply_error: None,
            operation: 0,
        }
    }
}

pub(super) fn persist<R: ApiKeyRoute>(
    settings: &SettingsState,
    saved: &SavedProfile<R>,
) -> Result<(), String> {
    save_profile(settings, R::DOCUMENT, saved, R::UNENCODABLE)
}

/// The grant that brings back a saved consent, or `None` when nothing should be granted:
/// no saved consent, route off, no stored key, a grant already live, or a key change running.
pub(super) fn standing_grant<R: ApiKeyRoute, D>(
    saved: &SavedProfile<R>,
    selected: bool,
    snapshot: &Snapshot<D>,
) -> Option<ConsentGrant> {
    let classes = R::standing_classes(saved.consent.as_ref()?, &snapshot.model)?;
    if !saved.enabled
        || !selected
        || !snapshot.credential_stored
        || snapshot.credential_deletion_pending
        || snapshot.consent.is_some()
        || snapshot.in_flight
    {
        return None;
    }
    grant_for(snapshot, classes.clone())
}

impl<R: ApiKeyRoute> StandingConsent for ApiKeyHost<R> {
    type Service = Service<R::Protocol>;
    type Error = Error;
    fn standing_service(&self) -> Option<(Self::Service, bool)> {
        let saved = self.saved.as_ref()?;
        (saved.enabled && saved.consent.is_some()).then(|| Some((self.service.clone()?, true)))?
    }
    fn same_service(a: &Self::Service, b: &Self::Service) -> bool {
        a.same_instance(b)
    }
    fn sync_presence(service: &Self::Service) -> jargon_direct_api::Result<()> {
        if !service.snapshot()?.credential_stored {
            service.sync_credential_presence()?;
        }
        Ok(())
    }
    fn grant(&self, service: &Self::Service) -> jargon_direct_api::Result<()> {
        let snapshot = service.snapshot()?;
        match self
            .saved
            .as_ref()
            .and_then(|saved| standing_grant::<R, _>(saved, true, &snapshot))
        {
            Some(grant) => service.grant_consent(grant),
            None => Ok(()),
        }
    }
    fn reapply_error(&mut self) -> &mut Option<Error> {
        &mut self.reapply_error
    }
}

impl Runtime {
    pub(super) fn is_route<R: ApiKeyRoute>(&self) -> bool {
        self.rewrite_route.load(Ordering::Acquire) == R::ROUTE
    }
    fn api_host<R: ApiKeyRoute>(&self) -> Result<MutexGuard<'_, ApiKeyHost<R>>, String> {
        R::host(self).lock().map_err(|_| R::UNAVAILABLE.into())
    }
    pub(super) fn api_service<R: ApiKeyRoute>(&self) -> Result<Service<R::Protocol>, String> {
        self.api_host::<R>()?
            .service
            .clone()
            .ok_or_else(|| R::SELECT_FIRST.into())
    }
    /// Brings back the consent the user saved for this key. Runs after a restart, a route
    /// switch or a privacy purge and before a rewrite, never on a status read.
    pub(super) fn reapply_api_consent<R: ApiKeyRoute>(&self) {
        if self.is_route::<R>() {
            reapply_standing_consent(&**R::host(self));
        }
    }
    pub(super) fn cancel_api_authority<R: ApiKeyRoute>(&self) -> Result<(), String> {
        let mut host = self.api_host::<R>()?;
        host.operation = host.operation.wrapping_add(1);
        if let Some(service) = &host.service {
            service.revoke_consent().map_err(R::describe)?;
        }
        drop(host);
        self.reapply_api_consent::<R>();
        Ok(())
    }
    pub(super) fn initialize_api<R: ApiKeyRoute>(
        &self,
        settings: &SettingsState,
    ) -> Result<(), String> {
        {
            let _authority = self.authority()?;
            let mut host = self.api_host::<R>()?;
            if host.initialized {
                return Ok(());
            }
            self.load_api::<R>(settings, &mut host)?;
        }
        self.reapply_api_consent::<R>();
        Ok(())
    }
    fn load_api<R: ApiKeyRoute>(
        &self,
        settings: &SettingsState,
        host: &mut ApiKeyHost<R>,
    ) -> Result<(), String> {
        if let Some(saved) = load_profile::<SavedProfile<R>>(settings, R::DOCUMENT, R::UNREADABLE)?
        {
            let service = R::connect(self, settings, saved.profile.clone())?;
            if saved.enabled && self.restores::<R>(settings) {
                self.rewrite_route.store(R::ROUTE, Ordering::Release);
                // A key saved in an earlier run is ready without a click: presence only, no
                // Keychain prompt; the key itself is read when a request needs it.
                if let Err(error) = service.sync_credential_presence() {
                    host.error = Some(error);
                }
            }
            host.service = Some(service);
            host.saved = Some(saved);
        }
        host.initialized = true;
        Ok(())
    }
    fn restores<R: ApiKeyRoute>(&self, settings: &SettingsState) -> bool {
        match R::REMEMBERED {
            Remembered::ByProfile => true,
            Remembered::ByLastChoice => {
                self.rewrite_route.load(Ordering::Acquire) == 0
                    && super::route_persist::read(settings)
                        .ok()
                        .flatten()
                        .is_some_and(|route| route.route == R::ROUTE)
            }
        }
    }
    /// Settings Restore or Reopen: the saved profile may have changed underneath, so the
    /// connection is rebuilt from it.
    pub(super) fn refresh_api<R: ApiKeyRoute>(
        &self,
        settings: &SettingsState,
    ) -> Result<(), String> {
        {
            let mut authority = self.authority()?;
            clear_session(&mut authority);
            let mut host = self.api_host::<R>()?;
            if let Some(service) = &host.service {
                service.revoke_consent().map_err(R::describe)?;
            }
            *host = ApiKeyHost::default();
            if R::REMEMBERED == Remembered::ByLastChoice && self.is_route::<R>() {
                self.rewrite_route.store(0, Ordering::Release);
            }
        }
        self.initialize_api::<R>(settings)
    }
    /// A read of in-memory state only: no consent change and no Keychain access.
    pub(super) fn api_status<R: ApiKeyRoute>(&self) -> Result<serde_json::Value, String> {
        let host = self.api_host::<R>()?;
        let snapshot = host
            .service
            .as_ref()
            .map(Service::snapshot)
            .transpose()
            .map_err(R::describe)?;
        let mut status = serde_json::json!({
            "snapshot": snapshot,
            "enabled": host.saved.as_ref().is_some_and(|saved| saved.enabled),
            "selected": self.is_route::<R>(),
            "profileAvailable": host.saved.is_some(),
            "error": host.error.as_ref().or(host.reapply_error.as_ref()),
        });
        if let Some(model) = R::DEFAULT_MODEL {
            status["defaultModel"] = model.into();
        }
        Ok(status)
    }
    pub(super) fn publish_api<R: ApiKeyRoute>(&self, app: &tauri::AppHandle) {
        if let Ok(status) = self.api_status::<R>() {
            let _ = app.emit_to("main", R::EVENT, status);
        }
        R::published(self, app);
    }
}

/// The commands an API-key route's pane sends. Closed: unknown kinds and fields are refused.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Command {
    Status {},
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
    /// The account's own model list. One authenticated GET, only when asked for.
    ListModels {},
    /// Ends consent (it was granted for one model); the pane re-grants.
    SetModel {
        model: String,
    },
    /// One tiny real request with the stored key and the route's model. Only a click sends it.
    TestConnection {},
}

pub(super) fn parse<R: ApiKeyRoute>(payload: &str) -> Result<Command, String> {
    let command: Command =
        jargon_domain::json_payload::decode_bounded(payload, 8192, R::TOO_LARGE, R::UNSUPPORTED)?;
    if R::DEFAULT_MODEL.is_none()
        && matches!(command, Command::ListModels {} | Command::SetModel { .. })
    {
        return Err(R::UNSUPPORTED.into());
    }
    Ok(command)
}

/// Runs one pane command on route `R`.
pub(super) async fn ipc<R: ApiKeyRoute>(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command = parse::<R>(&zeroize::Zeroizing::new(payload))?;
    let runtime = app.state::<Runtime>().inner().clone();
    let settings = app.state::<SettingsState>();
    runtime.initialize_api::<R>(&settings)?;
    let change = Change {
        app: &app,
        runtime: &runtime,
        settings: &settings,
    };
    match command {
        Command::Status {} => runtime.api_status::<R>(),
        Command::TestConnection {} => test_connection::<R>(&runtime).await,
        Command::ListModels {} => list_models::<R>(&runtime).await,
        Command::Select {} => {
            change
                .run::<ApiKeyHost<R>>(Kind::Routine, select::<R>)
                .await
        }
        command
            if R::REMEMBERED == Remembered::ByLastChoice
                && !runtime.is_route::<R>()
                && !matches!(command, Command::SetModel { .. }) =>
        {
            Err(R::SELECT_EXPLICITLY.into())
        }
        Command::SetKey { key } => {
            change
                .run::<ApiKeyHost<R>>(Kind::Routine, |step| set_key(step, key))
                .await
        }
        Command::RestoreKey {} => {
            change
                .run::<ApiKeyHost<R>>(Kind::Routine, restore_key::<R>)
                .await
        }
        Command::GrantConsent { classes } => {
            change
                .run::<ApiKeyHost<R>>(Kind::Routine, |step| grant_consent(step, classes))
                .await
        }
        Command::RevokeConsent {} => {
            change
                .run::<ApiKeyHost<R>>(Kind::Urgent, revoke_consent::<R>)
                .await
        }
        Command::Disconnect {} => {
            change
                .run::<ApiKeyHost<R>>(Kind::Disconnect, |step| disconnect(step, &app))
                .await
        }
        Command::Cancel {} => change.run::<ApiKeyHost<R>>(Kind::Urgent, cancel::<R>).await,
        Command::SetModel { model } => {
            change
                .run::<ApiKeyHost<R>>(Kind::Routine, |step| set_model(step, &model))
                .await
        }
    }
}

async fn test_connection<R: ApiKeyRoute>(runtime: &Runtime) -> Result<serde_json::Value, String> {
    // Reachable only with a stored key; nothing is sent otherwise.
    let service = runtime.api_service::<R>()?;
    let report = R::test(&service)
        .await
        .map_err(|error| connection_test_error(error, R::describe))?;
    serde_json::to_value(report).map_err(|_| "Could not encode the result.".into())
}

async fn list_models<R: ApiKeyRoute>(runtime: &Runtime) -> Result<serde_json::Value, String> {
    // Reachable only with a stored key; nothing is sent otherwise.
    let service = runtime.api_service::<R>()?;
    R::list_models(&service).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Waits for running work to finish before it changes the connection.
    Routine,
    /// Revocation and cancellation never wait behind a Keychain prompt or worker reservation.
    Urgent,
    /// Urgent, and holds back new work until the key is gone.
    Disconnect,
}

/// A connection host that runs commands through [`Change::run`].
pub(super) trait ConnectionHost: Sized + Send + 'static {
    type Protocol: Protocol;
    fn lock(runtime: &Runtime) -> Result<MutexGuard<'_, Self>, String>;
    /// Starts a command: makes it the newest operation and returns whether a request may be
    /// in flight with the provider.
    fn begin(&mut self) -> bool;
    fn operation(&self) -> u64;
    fn record(&mut self, error: Option<Error>);
    fn describe(error: Error) -> String;
    fn publish(runtime: &Runtime, app: &tauri::AppHandle);
    fn reapply(runtime: &Runtime);
    fn status(runtime: &Runtime) -> Result<serde_json::Value, String>;
    /// Runs after a disconnect removed the key.
    fn disconnected(_runtime: &Runtime, _app: &tauri::AppHandle) -> Result<(), String> {
        Ok(())
    }
}

impl<R: ApiKeyRoute> ConnectionHost for ApiKeyHost<R> {
    type Protocol = R::Protocol;
    fn lock(runtime: &Runtime) -> Result<MutexGuard<'_, Self>, String> {
        runtime.api_host::<R>()
    }
    fn begin(&mut self) -> bool {
        self.operation = self.operation.wrapping_add(1);
        self.service
            .as_ref()
            .and_then(|service| service.snapshot().ok())
            .is_some_and(|snapshot| snapshot.in_flight)
    }
    fn operation(&self) -> u64 {
        self.operation
    }
    fn record(&mut self, error: Option<Error>) {
        self.error = error;
    }
    fn describe(error: Error) -> String {
        R::describe(error)
    }
    fn publish(runtime: &Runtime, app: &tauri::AppHandle) {
        runtime.publish_api::<R>(app);
    }
    fn reapply(runtime: &Runtime) {
        runtime.reapply_api_consent::<R>();
    }
    fn status(runtime: &Runtime) -> Result<serde_json::Value, String> {
        runtime.api_status::<R>()
    }
    fn disconnected(runtime: &Runtime, app: &tauri::AppHandle) -> Result<(), String> {
        if R::REMEMBERED == Remembered::ByLastChoice {
            {
                let _authority = runtime.authority()?;
                if runtime.is_route::<R>() {
                    runtime.rewrite_route.store(0, Ordering::Release);
                }
            }
            runtime.publish_bundled(app);
        }
        Ok(())
    }
}

/// Records what a successful Keychain operation changed, under the host lock again.
pub(super) type Finish<H> = fn(&mut H, &SettingsState) -> Result<(), String>;

/// What a command leaves to run once the locks are released.
pub(super) struct Outcome<H: ConnectionHost> {
    /// A Keychain operation, which can block on a prompt.
    pub(super) operation: Option<CredentialOperation<H::Protocol>>,
    /// A profile save whose failure is reported only after the operation ran.
    pub(super) persistence: Result<(), String>,
    pub(super) finish: Option<Finish<H>>,
}
impl<H: ConnectionHost> Outcome<H> {
    pub(super) fn done() -> Self {
        Self::run(None)
    }
    pub(super) fn run(operation: Option<CredentialOperation<H::Protocol>>) -> Self {
        Self {
            operation,
            persistence: Ok(()),
            finish: None,
        }
    }
}

/// A command's view of the host while it holds the session and host locks.
pub(super) struct Step<'a, H> {
    pub(super) runtime: &'a Runtime,
    pub(super) settings: &'a SettingsState,
    pub(super) host: MutexGuard<'a, H>,
}
type ApiStep<'a, R> = Step<'a, ApiKeyHost<R>>;
type ApiOutcome<R> = Outcome<ApiKeyHost<R>>;
impl<R: ApiKeyRoute> ApiStep<'_, R> {
    /// Revoking, or changing or removing the key, or picking another model ends the saved
    /// consent.
    fn end_saved_consent(&mut self) -> Result<(), String> {
        if let Some(saved) = self.host.saved.as_mut() {
            if saved.consent.take().is_some() {
                persist::<R>(self.settings, saved)?;
            }
        }
        Ok(())
    }
    fn service(&self) -> Result<Service<R::Protocol>, String> {
        self.host
            .service
            .clone()
            .ok_or_else(|| R::SELECT_FIRST.into())
    }
    /// The service, with any live consent revoked: every change asks for consent again.
    fn revoked(&self) -> Result<Service<R::Protocol>, String> {
        let service = self.service()?;
        service.revoke_consent().map_err(R::describe)?;
        Ok(service)
    }
    fn require_selected(&self) -> Result<(), String> {
        if self.runtime.is_route::<R>()
            && self.host.saved.as_ref().is_some_and(|saved| saved.enabled)
        {
            Ok(())
        } else {
            Err(R::SELECT_EXPLICITLY.into())
        }
    }
}

fn select<R: ApiKeyRoute>(step: &mut ApiStep<'_, R>) -> Result<ApiOutcome<R>, String> {
    let saved = Saved {
        profile: step
            .host
            .saved
            .as_ref()
            .map_or_else(R::new_profile, |saved| saved.profile.clone()),
        enabled: true,
        consent: step
            .host
            .saved
            .as_ref()
            .and_then(|saved| saved.consent.clone()),
    };
    persist::<R>(step.settings, &saved)?;
    if step.host.service.is_none() {
        step.host.service = Some(R::connect(
            step.runtime,
            step.settings,
            saved.profile.clone(),
        )?);
    }
    step.host.saved = Some(saved);
    let runtime = step.runtime;
    runtime
        .local_endpoint
        .disconnect()
        .map_err(|error| error.to_string())?;
    runtime.release_bundled()?;
    R::deactivate_others(runtime, step.settings)?;
    if R::REMEMBERED == Remembered::ByLastChoice {
        super::route_persist::remember(step.settings, R::ROUTE, None)?;
    }
    runtime.rewrite_route.store(R::ROUTE, Ordering::Release);
    step.revoked()?;
    Ok(Outcome::done())
}

fn set_key<R: ApiKeyRoute>(
    step: &mut ApiStep<'_, R>,
    key: String,
) -> Result<ApiOutcome<R>, String> {
    step.end_saved_consent()?;
    let service = step.revoked()?;
    step.require_selected()?;
    let key = ApiKey::new(key).map_err(R::describe)?;
    let operation = service.prepare_set_key(key).map_err(R::describe)?;
    Ok(Outcome::run(Some(operation)))
}

fn restore_key<R: ApiKeyRoute>(step: &mut ApiStep<'_, R>) -> Result<ApiOutcome<R>, String> {
    let service = step.revoked()?;
    step.require_selected()?;
    let operation = service.prepare_restore_key().map_err(R::describe)?;
    Ok(Outcome::run(Some(operation)))
}

fn grant_consent<R: ApiKeyRoute>(
    step: &mut ApiStep<'_, R>,
    classes: BTreeSet<DataClass>,
) -> Result<ApiOutcome<R>, String> {
    let service = step.revoked()?;
    step.require_selected()?;
    let snapshot = service.snapshot().map_err(R::describe)?;
    let grant = grant_for(&snapshot, classes.clone()).ok_or("Consent revision exhausted.")?;
    service.grant_consent(grant).map_err(R::describe)?;
    if let Some(saved) = step.host.saved.as_mut() {
        saved.consent = Some(R::consent(snapshot.model, classes));
        persist::<R>(step.settings, saved)?;
    }
    Ok(Outcome::done())
}

fn revoke_consent<R: ApiKeyRoute>(step: &mut ApiStep<'_, R>) -> Result<ApiOutcome<R>, String> {
    step.end_saved_consent()?;
    step.revoked()?;
    Ok(Outcome::done())
}

fn disconnect<R: ApiKeyRoute>(
    step: &mut ApiStep<'_, R>,
    app: &tauri::AppHandle,
) -> Result<ApiOutcome<R>, String> {
    step.end_saved_consent()?;
    let service = step.revoked()?;
    let saved = step.host.saved.as_mut().ok_or(R::PROFILE_UNAVAILABLE)?;
    saved.enabled = false;
    let persistence = persist::<R>(step.settings, saved).and_then(|()| {
        if R::REMEMBERED == Remembered::ByLastChoice {
            super::route_persist::forget(step.settings, R::ROUTE)
        } else {
            Ok(())
        }
    });
    super::diagnostics::cancel_preview(app);
    let operation = service.prepare_disconnect().map_err(R::describe)?;
    Ok(Outcome {
        operation: Some(operation),
        persistence,
        finish: None,
    })
}

fn cancel<R: ApiKeyRoute>(step: &mut ApiStep<'_, R>) -> Result<ApiOutcome<R>, String> {
    step.service()?.cancel_current().map_err(R::describe)?;
    Ok(Outcome::done())
}

fn set_model<R: ApiKeyRoute>(
    step: &mut ApiStep<'_, R>,
    model: &str,
) -> Result<ApiOutcome<R>, String> {
    step.end_saved_consent()?;
    let service = step.revoked()?;
    R::pick_model(
        &service,
        model,
        step.host.saved.as_mut().map(|saved| &mut saved.profile),
    )?;
    let persistence = step
        .host
        .saved
        .as_ref()
        .map_or(Ok(()), |saved| persist::<R>(step.settings, saved));
    Ok(Outcome {
        operation: None,
        persistence,
        finish: None,
    })
}

/// What every connection-changing command needs: the window, the runtime and the settings.
pub(super) struct Change<'a> {
    pub(super) app: &'a tauri::AppHandle,
    pub(super) runtime: &'a Runtime,
    pub(super) settings: &'a SettingsState,
}
impl Change<'_> {
    /// Ends the current draft's session, runs `command` under the session and host locks, then
    /// runs any Keychain operation it prepared with the locks released. A newer command that
    /// ran meanwhile wins: this one then reports itself cancelled.
    pub(super) async fn run<H: ConnectionHost>(
        &self,
        kind: Kind,
        command: impl FnOnce(&mut Step<'_, H>) -> Result<Outcome<H>, String>,
    ) -> Result<serde_json::Value, String> {
        let runtime = self.runtime;
        let mut reservation = match kind {
            Kind::Routine => Some(runtime.reserve_maintenance()?),
            Kind::Urgent | Kind::Disconnect => None,
        };
        let (outcome, operation) = {
            let mut authority = runtime.authority()?;
            clear_session(&mut authority);
            if kind == Kind::Disconnect {
                authority.workers += 1;
                reservation = Some(RuntimeReservation(
                    runtime.clone(),
                    authority.coordinator.snapshot().generation,
                ));
            }
            let mut host = H::lock(runtime)?;
            let had_remote_attempt = host.begin();
            host.record((kind != Kind::Routine && had_remote_attempt).then(|| cancelled(true)));
            let mut step = Step {
                runtime,
                settings: self.settings,
                host,
            };
            let outcome = command(&mut step)?;
            (outcome, step.host.operation())
        };
        runtime.publish_composition(self.app);
        H::publish(runtime, self.app);
        let mut result = match outcome.operation {
            Some(prepared) => tauri::async_runtime::spawn_blocking(move || prepared.execute())
                .await
                .map_err(|_| "Keychain worker failed.")?,
            None => Ok(()),
        };
        {
            let _authority = runtime.authority()?;
            let mut host = H::lock(runtime)?;
            if host.operation() != operation {
                result = Err(cancelled(false));
            } else if let Err(error) = &result {
                host.record(Some(error.clone()));
            } else if let Some(finish) = outcome.finish {
                finish(&mut host, self.settings)?;
            }
        }
        drop(reservation);
        if result.is_ok() && kind == Kind::Disconnect {
            H::disconnected(runtime, self.app)?;
        }
        H::reapply(runtime);
        H::publish(runtime, self.app);
        outcome.persistence?;
        result.map_err(H::describe)?;
        H::status(runtime)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A host whose service is a shared counter of grants, and whose Keychain check can swap
    /// the saved state underneath, as another command would.
    #[derive(Default)]
    struct Host {
        consent: bool,
        service: Option<Arc<Mutex<u32>>>,
        sync_fails: bool,
        error: Option<&'static str>,
        reapply_error: Option<&'static str>,
    }
    thread_local! {
        static DURING_SYNC: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
            const { std::cell::RefCell::new(None) };
    }
    impl StandingConsent for Host {
        type Service = (Arc<Mutex<u32>>, bool);
        type Error = &'static str;
        fn standing_service(&self) -> Option<(Self::Service, bool)> {
            self.consent
                .then(|| Some(((self.service.clone()?, self.sync_fails), true)))
                .flatten()
        }
        fn same_service(a: &Self::Service, b: &Self::Service) -> bool {
            Arc::ptr_eq(&a.0, &b.0)
        }
        fn sync_presence(service: &Self::Service) -> Result<(), Self::Error> {
            if let Some(during) = DURING_SYNC.with(|slot| slot.borrow_mut().take()) {
                during();
            }
            if service.1 {
                Err("keychain")
            } else {
                Ok(())
            }
        }
        fn grant(&self, service: &Self::Service) -> Result<(), Self::Error> {
            *service.0.lock().unwrap() += 1;
            Ok(())
        }
        fn reapply_error(&mut self) -> &mut Option<Self::Error> {
            &mut self.reapply_error
        }
    }
    fn host(sync_fails: bool) -> (Arc<Mutex<Host>>, Arc<Mutex<u32>>) {
        let grants = Arc::new(Mutex::new(0));
        let host = Arc::new(Mutex::new(Host {
            consent: true,
            service: Some(grants.clone()),
            sync_fails,
            ..Host::default()
        }));
        (host, grants)
    }

    #[test]
    fn a_standing_consent_is_granted_and_clears_a_stale_reapply_error() {
        let (host, grants) = host(false);
        host.lock().unwrap().reapply_error = Some("keychain");
        host.lock().unwrap().error = Some("rewrite");
        reapply_standing_consent(&*host);
        assert_eq!(*grants.lock().unwrap(), 1);
        let host = host.lock().unwrap();
        assert_eq!(host.reapply_error, None);
        assert_eq!(
            host.error,
            Some("rewrite"),
            "a rewrite's error is never touched"
        );
    }

    #[test]
    fn a_failed_keychain_check_is_shown_apart_from_the_rewrite_error() {
        let (host, grants) = host(true);
        host.lock().unwrap().error = Some("rewrite");
        reapply_standing_consent(&*host);
        assert_eq!(*grants.lock().unwrap(), 0);
        let host = host.lock().unwrap();
        assert_eq!(host.reapply_error, Some("keychain"));
        assert_eq!(host.error, Some("rewrite"));
    }

    #[test]
    fn a_consent_or_service_changed_during_the_keychain_check_is_left_alone() {
        for swap_service in [false, true] {
            let (host, grants) = host(false);
            let during = host.clone();
            DURING_SYNC.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    let mut host = during.lock().unwrap();
                    if swap_service {
                        host.service = Some(Arc::new(Mutex::new(0)));
                    } else {
                        host.consent = false;
                    }
                }))
            });
            reapply_standing_consent(&*host);
            assert_eq!(*grants.lock().unwrap(), 0, "swap_service={swap_service}");
            assert_eq!(host.lock().unwrap().reapply_error, None);
        }
    }
}

/// The status the panes read and the profiles saved to the vault, as the separate OpenAI
/// direct and Anthropic hosts wrote them before they shared this one.
#[cfg(test)]
mod format_tests {
    use super::super::anthropic::AnthropicRoute;
    use super::super::direct::DirectRoute;
    use super::*;

    fn runtime() -> (Runtime, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(root.path()).unwrap();
        let runtime = Runtime::with_rewrite_root(
            path.join("speech"),
            path.join("rewriting"),
            Arc::new(crate::chatgpt::ChatgptState::default()),
        )
        .unwrap();
        (runtime, root)
    }

    /// Installs `saved` with a service built from its profile and selects the route.
    fn connect<R: ApiKeyRoute>(
        runtime: &Runtime,
        saved: SavedProfile<R>,
        service: Service<R::Protocol>,
    ) {
        let mut host = R::host(runtime).lock().unwrap();
        host.service = Some(service);
        host.saved = Some(saved);
        drop(host);
        runtime.rewrite_route.store(R::ROUTE, Ordering::Release);
    }

    #[test]
    fn the_openai_direct_status_and_profile_read_as_before() {
        let (runtime, _root) = runtime();
        assert_eq!(
            runtime.api_status::<DirectRoute>().unwrap().to_string(),
            r#"{"enabled":false,"error":null,"profileAvailable":false,"selected":false,"snapshot":null}"#
        );
        let profile = jargon_direct_api::Profile {
            profile_id: "00000000-0000-4000-8000-0000000000d1".into(),
            revision: 1,
        };
        let saved: SavedProfile<DirectRoute> = Saved {
            profile: profile.clone(),
            enabled: true,
            consent: Some([DataClass::Request, DataClass::Preferences].into()),
        };
        let json = serde_json::to_string(&saved).unwrap();
        assert_eq!(
            json,
            r#"{"profile":{"profileId":"00000000-0000-4000-8000-0000000000d1","revision":1},"enabled":true,"consent":["request","preferences"]}"#
        );
        serde_json::from_str::<SavedProfile<DirectRoute>>(&json).unwrap();
        let service = Service::<jargon_direct_api::OpenAi>::new(profile).unwrap();
        connect::<DirectRoute>(&runtime, saved, service);
        assert_eq!(
            runtime.api_status::<DirectRoute>().unwrap().to_string(),
            concat!(
                r#"{"enabled":true,"error":null,"profileAvailable":true,"selected":true,"#,
                r#""snapshot":{"consent":null,"consentRevision":0,"credentialDeletionPending":false,"#,
                r#""credentialStored":false,"inFlight":false,"model":"gpt-6-luna","#,
                r#""origin":"https://api.openai.com","profileId":"00000000-0000-4000-8000-0000000000d1","#,
                r#""providerResponseObserved":false,"routeDisclosure":null}}"#
            )
        );
    }

    #[test]
    fn the_anthropic_status_and_profile_read_as_before() {
        let (runtime, _root) = runtime();
        assert_eq!(
            runtime.api_status::<AnthropicRoute>().unwrap().to_string(),
            r#"{"defaultModel":"claude-haiku-5-5","enabled":false,"error":null,"profileAvailable":false,"selected":false,"snapshot":null}"#
        );
        let profile = jargon_direct_api::anthropic::Profile {
            profile_id: "00000000-0000-4000-8000-0000000000a1".into(),
            revision: jargon_direct_api::PROFILE_REVISION,
            model: Some("claude-sonnet-5-5".into()),
            capabilities: Some(jargon_direct_api::anthropic::ModelCapabilities {
                image_input: Some(true),
                structured_outputs: Some(false),
                low_effort: None,
            }),
        };
        let saved: SavedProfile<AnthropicRoute> = Saved {
            profile: profile.clone(),
            enabled: true,
            consent: Some(AnthropicRoute::consent(
                "claude-sonnet-5-5".into(),
                [DataClass::Request, DataClass::Image].into(),
            )),
        };
        let json = serde_json::to_string(&saved).unwrap();
        assert_eq!(
            json,
            concat!(
                r#"{"profile":{"profileId":"00000000-0000-4000-8000-0000000000a1","revision":1,"#,
                r#""model":"claude-sonnet-5-5","capabilities":{"imageInput":true,"#,
                r#""structuredOutputs":false,"lowEffort":null}},"enabled":true,"#,
                r#""consent":{"model":"claude-sonnet-5-5","classes":["request","image"]}}"#
            )
        );
        serde_json::from_str::<SavedProfile<AnthropicRoute>>(&json).unwrap();
        let service = Service::<jargon_direct_api::anthropic::Anthropic>::new(profile).unwrap();
        connect::<AnthropicRoute>(&runtime, saved, service);
        assert_eq!(
            runtime.api_status::<AnthropicRoute>().unwrap().to_string(),
            concat!(
                r#"{"defaultModel":"claude-haiku-5-5","enabled":true,"error":null,"#,
                r#""profileAvailable":true,"selected":true,"snapshot":{"consent":null,"#,
                r#""consentRevision":0,"credentialDeletionPending":false,"credentialStored":false,"#,
                r#""inFlight":false,"model":"claude-sonnet-5-5","origin":"https://api.anthropic.com","#,
                r#""profileId":"00000000-0000-4000-8000-0000000000a1","providerResponseObserved":false}}"#
            )
        );
    }
}
