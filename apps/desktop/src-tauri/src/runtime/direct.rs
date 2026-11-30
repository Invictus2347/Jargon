//! The OpenAI direct route on the shared API-key host. Explicit selection and Keychain
//! operations only; no passive credential reads.
use super::api_connections::{self, ApiKeyHost, ApiKeyRoute, Remembered};
use super::*;
use jargon_direct_api::{ConnectionTest, DataClass, OpenAi, Profile, Service};
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;

pub(super) type DirectHost = ApiKeyHost<DirectRoute>;
pub(super) struct DirectRoute;
impl ApiKeyRoute for DirectRoute {
    type Protocol = OpenAi;
    type Profile = Profile;
    type Consent = BTreeSet<DataClass>;
    const ROUTE: u8 = 2;
    const DOCUMENT: &'static str = "88e2f8dc-f466-433a-9cd4-32c41cf39444";
    const EVENT: &'static str = "direct-status-v1";
    const REMEMBERED: Remembered = Remembered::ByProfile;
    const DEFAULT_MODEL: Option<&'static str> = None;
    const UNAVAILABLE: &'static str = "Direct connection unavailable.";
    const SELECT_FIRST: &'static str = "Select a direct API profile first.";
    const SELECT_EXPLICITLY: &'static str =
        "Explicitly select this direct profile before using it.";
    const PROFILE_UNAVAILABLE: &'static str = "Direct profile unavailable.";
    const UNREADABLE: &'static str = "Saved direct profile is unreadable.";
    const UNENCODABLE: &'static str = "Could not encode connection metadata.";
    const TOO_LARGE: &'static str = "Direct API command is too large.";
    const UNSUPPORTED: &'static str = "Unsupported direct API command.";
    fn host(runtime: &Runtime) -> &Arc<Mutex<DirectHost>> {
        &runtime.direct
    }
    fn new_profile() -> Profile {
        Profile {
            profile_id: uuid::Uuid::new_v4().to_string(),
            revision: jargon_direct_api::PROFILE_REVISION,
        }
    }
    fn connect(
        _runtime: &Runtime,
        _settings: &crate::settings::SettingsState,
        profile: Profile,
    ) -> Result<Service<OpenAi>, String> {
        Service::<OpenAi>::new(profile).map_err(|error| error.to_string())
    }
    fn describe(error: jargon_direct_api::Error) -> String {
        error.to_string()
    }
    /// One fixed model, so a saved consent always applies.
    fn standing_classes<'a>(
        consent: &'a Self::Consent,
        _model: &str,
    ) -> Option<&'a BTreeSet<DataClass>> {
        Some(consent)
    }
    fn consent(_model: String, classes: BTreeSet<DataClass>) -> Self::Consent {
        classes
    }
    fn deactivate_others(
        runtime: &Runtime,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        runtime.deactivate_router(settings)
    }
    /// The bundled pane shows whether this route took over.
    fn published(runtime: &Runtime, app: &tauri::AppHandle) {
        runtime.publish_bundled(app);
    }
    fn test(
        service: &Service<OpenAi>,
    ) -> impl std::future::Future<Output = jargon_direct_api::Result<ConnectionTest>> + Send + '_
    {
        service.test_connection()
    }
}

impl Runtime {
    // Values are a single native route: 0 local endpoint, 1 bundled, 2 direct API.
    pub(super) fn is_direct(&self) -> bool {
        self.is_route::<DirectRoute>()
    }
    pub(super) fn is_bundled(&self) -> bool {
        self.rewrite_route.load(Ordering::Acquire) == 1
    }
    pub(super) fn direct_service(&self) -> Result<Service<OpenAi>, String> {
        self.api_service::<DirectRoute>()
    }
    pub(super) fn reapply_direct_consent(&self) {
        self.reapply_api_consent::<DirectRoute>();
    }
    pub(super) fn rewrite_consent_revision(&self) -> Result<u32, String> {
        if self.is_direct() {
            self.reapply_direct_consent();
        } else if self.is_router() {
            self.reapply_router_consent();
        } else if self.is_anthropic() {
            self.reapply_anthropic_consent();
        }
        if self.is_chatgpt() {
            Ok(self.chatgpt.connection()?.model_profile_revision)
        } else if let Some(provider) = self.cli_provider() {
            Ok(crate::local_cli::connection(provider).model_profile_revision)
        } else if self.is_router() {
            self.router_service()?
                .snapshot()
                .map_err(|e| e.to_string())?
                .connection
                .consent
                .map(|g| g.revision)
                .ok_or_else(|| "Allow text consent for OpenRouter first.".into())
        } else if self.is_direct() {
            self.direct_service()?
                .snapshot()
                .map_err(|e| e.to_string())?
                .consent
                .map(|g| g.revision)
                .ok_or_else(|| "Allow text consent for the direct connection first.".into())
        } else if self.is_anthropic() {
            // The Anthropic service rejects any request whose policy revision differs
            // from the user's current sharing grant, so this must be that revision.
            self.anthropic_service()?
                .snapshot()
                .map_err(super::anthropic::describe)?
                .consent
                .map(|g| g.revision)
                .ok_or_else(|| "Allow text sharing for Anthropic first.".into())
        } else {
            Ok(0)
        }
    }
    pub(super) fn cancel_direct_authority(&self) -> Result<(), String> {
        self.cancel_api_authority::<DirectRoute>()
    }
    /// Caller owns native authority. Route changes revoke consent but do not delete keys.
    pub(super) fn deactivate_direct(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        let mut host = self.direct.lock().map_err(|_| DirectRoute::UNAVAILABLE)?;
        host.operation = host.operation.wrapping_add(1);
        if let Some(service) = &host.service {
            service.revoke_consent().map_err(|e| e.to_string())?;
        }
        if let Some(saved) = host.saved.as_mut() {
            saved.enabled = false;
            api_connections::persist::<DirectRoute>(settings, saved)?;
        }
        // Another route is taking over: an Anthropic or ChatGPT choice must not come back.
        super::route_persist::forget_agent_routes(settings)?;
        Ok(())
    }
    pub(crate) fn initialize_direct(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        self.initialize_api::<DirectRoute>(settings)
    }
    pub(crate) fn refresh_direct_metadata(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        self.refresh_api::<DirectRoute>(settings)
    }
    pub(super) fn publish_direct(&self, app: &tauri::AppHandle) {
        self.publish_api::<DirectRoute>(app);
    }
}

#[tauri::command]
pub async fn direct_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    api_connections::ipc::<DirectRoute>(app, payload).await
}

#[cfg(test)]
mod consent_tests {
    use super::*;
    use api_connections::{parse, standing_grant, Saved, SavedProfile};
    use jargon_direct_api::{RouteDisclosure, Snapshot};

    type SavedDirect = SavedProfile<DirectRoute>;

    fn saved(consent: Option<BTreeSet<DataClass>>) -> SavedDirect {
        Saved {
            profile: Profile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: 1,
            },
            enabled: true,
            consent,
        }
    }

    fn snapshot() -> Snapshot<Option<RouteDisclosure>> {
        Snapshot {
            profile_id: uuid::Uuid::new_v4().to_string(),
            origin: jargon_direct_api::ORIGIN.into(),
            model: jargon_direct_api::MODEL.into(),
            credential_stored: true,
            credential_deletion_pending: false,
            consent_revision: 4,
            consent: None,
            in_flight: false,
            provider_response_observed: false,
            route_disclosure: None,
        }
    }

    fn classes() -> BTreeSet<DataClass> {
        BTreeSet::from([DataClass::Request, DataClass::Preferences])
    }

    /// After a relaunch the saved consent is granted again, for exactly the classes the user
    /// allowed, with a newer revision so the service accepts it.
    #[test]
    fn a_saved_consent_is_granted_again_with_the_same_classes() {
        let grant =
            standing_grant::<DirectRoute, _>(&saved(Some(classes())), true, &snapshot()).unwrap();
        assert_eq!(grant.classes, classes());
        assert_eq!(grant.revision, 5);
        assert_eq!(grant.origin, jargon_direct_api::ORIGIN);
        assert_eq!(grant.model, jargon_direct_api::MODEL);
    }

    /// Nothing is granted that the user did not allow, or when the key or route is not there.
    #[test]
    fn nothing_is_granted_without_a_saved_consent_a_key_or_the_route() {
        assert!(standing_grant::<DirectRoute, _>(&saved(None), true, &snapshot()).is_none());
        assert!(
            standing_grant::<DirectRoute, _>(&saved(Some(classes())), false, &snapshot()).is_none()
        );
        let mut off = saved(Some(classes()));
        off.enabled = false;
        assert!(standing_grant::<DirectRoute, _>(&off, true, &snapshot()).is_none());
        let mut no_key = snapshot();
        no_key.credential_stored = false;
        assert!(standing_grant::<DirectRoute, _>(&saved(Some(classes())), true, &no_key).is_none());
        let mut changing = snapshot();
        changing.credential_deletion_pending = true;
        assert!(
            standing_grant::<DirectRoute, _>(&saved(Some(classes())), true, &changing).is_none()
        );
        let mut live = snapshot();
        live.consent = Some(
            standing_grant::<DirectRoute, _>(&saved(Some(classes())), true, &snapshot()).unwrap(),
        );
        assert!(standing_grant::<DirectRoute, _>(&saved(Some(classes())), true, &live).is_none());
    }

    /// The consent is stored with the profile, survives a restart as stored, and an older
    /// record without it still reads (as no consent).
    #[test]
    fn consent_is_stored_with_the_profile_and_older_records_still_read() {
        let stored = serde_json::to_value(saved(Some(classes()))).unwrap();
        let back: SavedDirect = serde_json::from_value(stored).unwrap();
        assert_eq!(back.consent, Some(classes()));
        let older = serde_json::json!({
            "profile": {"profileId": uuid::Uuid::new_v4().to_string(), "revision": 1},
            "enabled": true
        });
        assert!(serde_json::from_value::<SavedDirect>(older)
            .unwrap()
            .consent
            .is_none());
    }

    /// The direct route has one fixed model: model commands are refused before anything runs.
    #[test]
    fn model_commands_are_refused_on_the_direct_route() {
        for payload in [
            r#"{"kind":"list_models"}"#,
            r#"{"kind":"set_model","model":"gpt-x"}"#,
        ] {
            assert_eq!(
                parse::<DirectRoute>(payload).err().as_deref(),
                Some("Unsupported direct API command.")
            );
        }
        assert!(parse::<DirectRoute>(r#"{"kind":"test_connection"}"#).is_ok());
    }
}
