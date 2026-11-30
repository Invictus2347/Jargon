//! The Anthropic route on the shared API-key host: the OpenAI direct route's commands plus
//! the account's model list and a saved model pick.
use super::api_connections::{self, ApiKeyHost, ApiKeyRoute, Remembered};
use super::*;
use jargon_direct_api::anthropic::{Anthropic, ModelCapabilities, Profile};
use jargon_direct_api::{ConnectionTest, DataClass, Service};
use std::collections::BTreeSet;

pub(super) type AnthropicHost = ApiKeyHost<AnthropicRoute>;
pub(super) struct AnthropicRoute;

/// The saved consent: the classes, for the model they were allowed for. Picking another model
/// ends it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedConsent {
    model: String,
    classes: BTreeSet<DataClass>,
}

impl ApiKeyRoute for AnthropicRoute {
    type Protocol = Anthropic;
    type Profile = Profile;
    type Consent = SavedConsent;
    const ROUTE: u8 = 4;
    const DOCUMENT: &'static str = "e74eb07a-c671-451c-a3fa-a278e3d6ec60";
    const EVENT: &'static str = "anthropic-status-v1";
    const REMEMBERED: Remembered = Remembered::ByLastChoice;
    const DEFAULT_MODEL: Option<&'static str> = Some(jargon_direct_api::anthropic::MODEL);
    const UNAVAILABLE: &'static str = "Anthropic connection unavailable.";
    const SELECT_FIRST: &'static str = "Select an Anthropic profile first.";
    const SELECT_EXPLICITLY: &'static str = "Explicitly select this Anthropic profile first.";
    const PROFILE_UNAVAILABLE: &'static str = "Anthropic profile unavailable.";
    const UNREADABLE: &'static str = "Saved Anthropic profile is unreadable.";
    const UNENCODABLE: &'static str = "Could not encode Anthropic profile.";
    const TOO_LARGE: &'static str = "Anthropic command is too large.";
    const UNSUPPORTED: &'static str = "Unsupported Anthropic command.";
    fn host(runtime: &Runtime) -> &Arc<Mutex<AnthropicHost>> {
        &runtime.anthropic
    }
    fn new_profile() -> Profile {
        Profile {
            profile_id: uuid::Uuid::new_v4().to_string(),
            revision: jargon_direct_api::PROFILE_REVISION,
            model: None,
            capabilities: None,
        }
    }
    /// A connection whose list answers are saved with the profile.
    fn connect(
        runtime: &Runtime,
        settings: &crate::settings::SettingsState,
        profile: Profile,
    ) -> Result<Service<Anthropic>, String> {
        let service = Service::<Anthropic>::new(profile).map_err(describe)?;
        let (host, settings) = (Arc::downgrade(&runtime.anthropic), settings.clone());
        service
            .on_capabilities_learned(move |model, capabilities| {
                if let Some(host) = host.upgrade() {
                    remember_capabilities(&host, &settings, model, capabilities);
                }
            })
            .map_err(describe)?;
        Ok(service)
    }
    fn describe(error: jargon_direct_api::Error) -> String {
        describe(error)
    }
    /// A consent was given for one model; another model asks again.
    fn standing_classes<'a>(
        consent: &'a SavedConsent,
        model: &str,
    ) -> Option<&'a BTreeSet<DataClass>> {
        (consent.model == model).then_some(&consent.classes)
    }
    fn consent(model: String, classes: BTreeSet<DataClass>) -> SavedConsent {
        SavedConsent { model, classes }
    }
    fn deactivate_others(
        runtime: &Runtime,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        runtime.deactivate_direct(settings)?;
        runtime.deactivate_router(settings)
    }
    fn test(
        service: &Service<Anthropic>,
    ) -> impl std::future::Future<Output = jargon_direct_api::Result<ConnectionTest>> + Send + '_
    {
        service.test_connection()
    }
    async fn list_models(service: &Service<Anthropic>) -> Result<serde_json::Value, String> {
        let models = service.list_models().await.map_err(describe)?;
        serde_json::to_value(models).map_err(|_| "Could not encode models.".to_string())
    }
    fn pick_model(
        service: &Service<Anthropic>,
        model: &str,
        profile: Option<&mut Profile>,
    ) -> Result<(), String> {
        service.set_model(model).map_err(describe)?;
        let profile = profile.ok_or(Self::PROFILE_UNAVAILABLE)?;
        // An explicit pick is always recorded, even when it equals today's default, so a
        // later default change never moves a user who chose. What the account's list
        // reported for it is kept with it, so a relaunch knows it.
        profile.model = Some(model.to_owned());
        profile.capabilities = service.reported_capabilities().map_err(describe)?;
        Ok(())
    }
}

/// An Anthropic route error as the user reads it, wherever the host reports one.
pub(super) fn describe(error: jargon_direct_api::Error) -> String {
    format!("Anthropic direct API: {:?}", error.code)
}

/// Saves what the account's list reported for the picked model, when it differs from what the
/// profile holds, so the next launch starts from it. A failed save leaves the profile as it
/// is on disk and never fails the request that learned it; the next list answer tries again.
fn remember_capabilities(
    host: &Mutex<AnthropicHost>,
    settings: &crate::settings::SettingsState,
    model: &str,
    capabilities: ModelCapabilities,
) {
    let Ok(mut host) = host.lock() else {
        return;
    };
    let Some(saved) = host.saved.as_mut() else {
        return;
    };
    if saved.profile.model.as_deref() != Some(model)
        || saved.profile.capabilities == Some(capabilities)
    {
        return;
    }
    let mut next = saved.clone();
    next.profile.capabilities = Some(capabilities);
    if api_connections::persist::<AnthropicRoute>(settings, &next).is_ok() {
        *saved = next;
    }
}

impl Runtime {
    pub(super) fn is_anthropic(&self) -> bool {
        self.is_route::<AnthropicRoute>()
    }
    /// Brings back the consent the user saved for this key and model.
    pub(super) fn reapply_anthropic_consent(&self) {
        self.reapply_api_consent::<AnthropicRoute>();
    }
    pub(super) fn anthropic_service(&self) -> Result<Service<Anthropic>, String> {
        self.api_service::<AnthropicRoute>()
    }
    pub(super) fn cancel_anthropic_authority(&self) -> Result<(), String> {
        self.cancel_api_authority::<AnthropicRoute>()
    }
    pub(crate) fn refresh_anthropic_metadata(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        self.refresh_api::<AnthropicRoute>(settings)
    }
    pub(crate) fn initialize_anthropic(
        &self,
        settings: &crate::settings::SettingsState,
    ) -> Result<(), String> {
        self.initialize_api::<AnthropicRoute>(settings)
    }
    pub(super) fn publish_anthropic(&self, app: &tauri::AppHandle) {
        self.publish_api::<AnthropicRoute>(app);
    }
}

#[tauri::command]
pub async fn anthropic_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    api_connections::ipc::<AnthropicRoute>(app, payload).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A selected Anthropic route with a stored profile but no key and no consent.
    fn selected_without_consent() -> (Runtime, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let path = std::fs::canonicalize(root.path()).unwrap();
        let runtime = Runtime::with_rewrite_root(
            path.join("speech"),
            path.join("rewriting"),
            Arc::new(crate::chatgpt::ChatgptState::default()),
        )
        .unwrap();
        let service = Service::<Anthropic>::new(AnthropicRoute::new_profile()).unwrap();
        runtime.anthropic.lock().unwrap().service = Some(service);
        runtime
            .rewrite_route
            .store(AnthropicRoute::ROUTE, std::sync::atomic::Ordering::Release);
        (runtime, root)
    }

    /// The rewrite connection is what composition and replies report when it is missing.
    #[test]
    fn a_rewrite_without_a_key_names_the_anthropic_route() {
        let (runtime, _root) = selected_without_consent();
        assert_eq!(
            runtime.rewrite_connection().err().as_deref(),
            Some("Anthropic direct API: Disconnected")
        );
    }

    #[test]
    fn commands_are_closed_and_consent_is_explicit() {
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"grant_consent","classes":["request","preferences"]}"#
        )
        .is_ok());
        // Screenshots are their own class, granted explicitly like the others.
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"grant_consent","classes":["request","preferences","image"]}"#
        )
        .is_ok());
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"grant_consent","classes":["video"]}"#
        )
        .is_err());
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"select","key":"accidental"}"#
        )
        .is_err());
        assert!(api_connections::parse::<AnthropicRoute>(r#"{"kind":"set_key"}"#).is_err());
        assert!(api_connections::parse::<AnthropicRoute>(r#"{"kind":"list_models"}"#).is_ok());
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"set_model","model":"claude-haiku-5-5"}"#
        )
        .is_ok());
        assert!(api_connections::parse::<AnthropicRoute>(r#"{"kind":"set_model"}"#).is_err());
        assert!(api_connections::parse::<AnthropicRoute>(r#"{"kind":"test_connection"}"#).is_ok());
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"test_connection","key":"sk-nope"}"#
        )
        .is_err());
        assert!(api_connections::parse::<AnthropicRoute>(
            r#"{"kind":"list_models","url":"https://elsewhere.example"}"#
        )
        .is_err());
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;
    use api_connections::{standing_grant, Saved, SavedProfile};

    type SavedAnthropic = SavedProfile<AnthropicRoute>;

    fn classes() -> BTreeSet<DataClass> {
        BTreeSet::from([DataClass::Request, DataClass::Preferences])
    }

    fn saved(model: &str) -> SavedAnthropic {
        Saved {
            profile: Profile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: jargon_direct_api::PROFILE_REVISION,
                model: None,
                capabilities: None,
            },
            enabled: true,
            consent: Some(SavedConsent {
                model: model.into(),
                classes: classes(),
            }),
        }
    }

    fn snapshot(model: &str) -> jargon_direct_api::Snapshot<()> {
        jargon_direct_api::Snapshot {
            profile_id: uuid::Uuid::new_v4().to_string(),
            origin: jargon_direct_api::anthropic::ORIGIN.into(),
            model: model.into(),
            credential_stored: true,
            credential_deletion_pending: false,
            consent_revision: 2,
            consent: None,
            in_flight: false,
            provider_response_observed: false,
            route_disclosure: (),
        }
    }

    #[test]
    fn a_saved_consent_is_granted_again_for_the_same_model_only() {
        let grant =
            standing_grant::<AnthropicRoute, _>(&saved("claude-a"), true, &snapshot("claude-a"))
                .unwrap();
        assert_eq!(grant.classes, classes());
        assert_eq!(grant.revision, 3);
        assert_eq!(grant.model, "claude-a");
        assert!(
            standing_grant::<AnthropicRoute, _>(&saved("claude-a"), true, &snapshot("claude-b"))
                .is_none(),
            "a different model is a different consent"
        );
    }

    #[test]
    fn nothing_is_granted_without_a_key_or_with_the_route_off() {
        let mut no_key = snapshot("claude-a");
        no_key.credential_stored = false;
        assert!(standing_grant::<AnthropicRoute, _>(&saved("claude-a"), true, &no_key).is_none());
        assert!(standing_grant::<AnthropicRoute, _>(
            &saved("claude-a"),
            false,
            &snapshot("claude-a")
        )
        .is_none());
        let mut none = saved("claude-a");
        none.consent = None;
        assert!(standing_grant::<AnthropicRoute, _>(&none, true, &snapshot("claude-a")).is_none());
    }

    #[test]
    fn learned_capabilities_are_kept_only_for_the_pick_and_only_once_saved() {
        let learned = jargon_direct_api::anthropic::ModelCapabilities {
            image_input: Some(true),
            structured_outputs: Some(true),
            low_effort: Some(true),
        };
        let mut picked = saved("claude-sonnet-5-5");
        picked.profile.model = Some("claude-sonnet-5-5".into());
        let host = Mutex::new(AnthropicHost {
            saved: Some(picked),
            ..AnthropicHost::default()
        });
        // No vault is open, so the save fails: the profile stays as it is on disk.
        let settings =
            crate::settings::SettingsState::new(std::path::PathBuf::from("unused-fixture.db"));
        for model in ["claude-opus-5-5", "claude-sonnet-5-5"] {
            remember_capabilities(&host, &settings, model, learned);
            let host = host.lock().unwrap();
            assert_eq!(host.saved.as_ref().unwrap().profile.capabilities, None);
        }
    }

    #[test]
    fn a_picked_model_is_saved_with_its_reported_capabilities() {
        let mut picked = saved("claude-sonnet-5-5");
        picked.profile.model = Some("claude-sonnet-5-5".into());
        picked.profile.capabilities = Some(jargon_direct_api::anthropic::ModelCapabilities {
            image_input: Some(true),
            structured_outputs: Some(false),
            low_effort: None,
        });
        let back: SavedAnthropic =
            serde_json::from_value(serde_json::to_value(&picked).unwrap()).unwrap();
        assert_eq!(back.profile.capabilities, picked.profile.capabilities);
        let service = Service::<Anthropic>::new(back.profile).unwrap();
        assert_eq!(service.image_input(), Some(true));
    }

    #[test]
    fn consent_is_stored_with_the_profile_and_older_records_still_read() {
        let back: SavedAnthropic =
            serde_json::from_value(serde_json::to_value(saved("claude-a")).unwrap()).unwrap();
        assert_eq!(back.consent.unwrap().model, "claude-a");
        let older = serde_json::json!({
            "profile": {"profileId": uuid::Uuid::new_v4().to_string(), "revision": jargon_direct_api::PROFILE_REVISION},
            "enabled": true
        });
        assert!(serde_json::from_value::<SavedAnthropic>(older)
            .unwrap()
            .consent
            .is_none());
    }
}
