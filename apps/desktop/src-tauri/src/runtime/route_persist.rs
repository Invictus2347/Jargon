//! The chosen rewrite route survives a restart.
//!
//! Direct API and OpenRouter keep their own `enabled` flag; the Anthropic key route and the
//! ChatGPT plan route did not, so after a restart Jargon forgot them and the user had to pick
//! them again. This records which of those two was last chosen (and the ChatGPT model) in the
//! encrypted vault. Only metadata is stored: no key, token or account name.
//!
//! Every route switch other than Anthropic/ChatGPT itself passes through `deactivate_direct`
//! or `deactivate_router`, which call `forget_agent_routes`, so a stale choice cannot
//! override a later one.
use super::*;
use jargon_vault::{DocumentChange, DocumentKind};
use std::sync::atomic::Ordering;

/// The vault only stores records under UUID ids, so this is a fixed one.
const DOCUMENT: &str = "f57c78aa-63c9-4971-b9a6-b0161f41b1e5";
pub(super) const CHATGPT_ROUTE: u8 = 5;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedRoute {
    /// 0 when no persistent choice is recorded.
    pub route: u8,
    /// The ChatGPT model, when `route` is ChatGPT.
    #[serde(default)]
    pub model: Option<String>,
}

pub(super) fn read(
    settings: &crate::settings::SettingsState,
) -> Result<Option<SavedRoute>, String> {
    settings.with_vault(|vault| {
        vault
            .get_document(DocumentKind::ConnectionProfile, DOCUMENT)
            .map_err(|e| e.to_string())?
            .map(|document| {
                serde_json::from_value::<SavedRoute>(document.value)
                    .map_err(|_| "Saved route choice is unreadable.".to_string())
            })
            .transpose()
    })
}

fn write(settings: &crate::settings::SettingsState, saved: &SavedRoute) -> Result<(), String> {
    settings.with_vault(|vault| {
        let old = vault
            .get_document(DocumentKind::ConnectionProfile, DOCUMENT)
            .map_err(|e| e.to_string())?;
        if old
            .as_ref()
            .and_then(|d| serde_json::from_value::<SavedRoute>(d.value.clone()).ok())
            .as_ref()
            == Some(saved)
        {
            return Ok(());
        }
        vault
            .apply_documents(&[DocumentChange::Put {
                kind: DocumentKind::ConnectionProfile,
                id: DOCUMENT.into(),
                expected_revision: old.map(|d| d.revision),
                schema_version: 1,
                value: serde_json::to_value(saved)
                    .map_err(|_| "Could not encode the route choice.")?,
            }])
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

/// Records `route` (Anthropic or ChatGPT) as the one to bring back after a restart.
pub(super) fn remember(
    settings: &crate::settings::SettingsState,
    route: u8,
    model: Option<&str>,
) -> Result<(), String> {
    write(
        settings,
        &SavedRoute {
            route,
            model: model.map(str::to_owned),
        },
    )
}

/// Forgets the recorded choice if it is `route`.
pub(super) fn forget(settings: &crate::settings::SettingsState, route: u8) -> Result<(), String> {
    if read(settings)?.is_some_and(|saved| saved.route == route) {
        write(
            settings,
            &SavedRoute {
                route: 0,
                model: None,
            },
        )?;
    }
    Ok(())
}

/// Forgets a recorded Anthropic or ChatGPT choice: another route is being selected.
pub(super) fn forget_agent_routes(settings: &crate::settings::SettingsState) -> Result<(), String> {
    if read(settings)?.is_some_and(|saved| saved.route != 0) {
        write(
            settings,
            &SavedRoute {
                route: 0,
                model: None,
            },
        )?;
    }
    Ok(())
}

impl Runtime {
    /// After launch: brings back the ChatGPT route chosen in the last run. The sign-in is found
    /// by its presence alone, so nothing is read from the Keychain and nothing prompts at
    /// launch; the key-down prewarm of the first dictation reads it, renews the token if it
    /// expired while the Mac slept or the app was closed, and finds out then if the provider
    /// revoked the sign-in. The route is restored only if no other route was restored first.
    pub(crate) fn restore_chatgpt_route(&self, app: &tauri::AppHandle) {
        let settings = app.state::<crate::settings::SettingsState>();
        let Ok(Some(saved)) = read(&settings) else {
            return;
        };
        let Some(model) = saved.model.filter(|_| saved.route == CHATGPT_ROUTE) else {
            return;
        };
        if self.rewrite_route.load(Ordering::Acquire) != 0 || !self.chatgpt.sign_in_saved() {
            return;
        }
        self.chatgpt.restore_selection(&model);
        self.rewrite_route.store(CHATGPT_ROUTE, Ordering::Release);
        self.publish_composition(app);
        self.publish_bundled(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every provider switch reads and writes these records, and the vault
    /// refuses any id that is not a UUID: a readable name here once made every
    /// switch fail with "Encrypted vault: InvalidInput".
    #[test]
    fn every_saved_route_record_is_one_the_real_vault_accepts() {
        let (settings, _directory) = crate::settings::fixture();
        // Nothing saved yet: switching away from a remembered route is a no-op, not an error.
        assert_eq!(read(&settings), Ok(None));
        assert_eq!(forget_agent_routes(&settings), Ok(()));
        assert_eq!(remember(&settings, CHATGPT_ROUTE, Some("gpt-x")), Ok(()));
        assert_eq!(
            read(&settings),
            Ok(Some(SavedRoute {
                route: CHATGPT_ROUTE,
                model: Some("gpt-x".into()),
            }))
        );
        assert_eq!(forget_agent_routes(&settings), Ok(()));
        assert_eq!(read(&settings).unwrap().map(|saved| saved.route), Some(0));

        use super::super::api_connections::{load_profile, save_profile, ApiKeyRoute};
        for document in [
            <super::super::direct::DirectRoute as ApiKeyRoute>::DOCUMENT,
            <super::super::anthropic::AnthropicRoute as ApiKeyRoute>::DOCUMENT,
            super::super::router::DOCUMENT,
            super::super::composition::LOCAL_PROFILE,
        ] {
            let value = serde_json::json!({"saved": document});
            assert_eq!(save_profile(&settings, document, &value, "encode"), Ok(()));
            assert_eq!(
                load_profile::<serde_json::Value>(&settings, document, "unreadable"),
                Ok(Some(value.clone()))
            );
            // Saving again replaces the stored revision.
            assert_eq!(save_profile(&settings, document, &value, "encode"), Ok(()));
        }
    }

    #[test]
    fn saved_route_round_trips_and_rejects_unknown_fields() {
        let saved = SavedRoute {
            route: CHATGPT_ROUTE,
            model: Some("gpt-x".into()),
        };
        let value = serde_json::to_value(&saved).unwrap();
        assert_eq!(serde_json::from_value::<SavedRoute>(value).unwrap(), saved);
        assert!(serde_json::from_value::<SavedRoute>(
            serde_json::json!({"route": 5, "model": "m", "token": "x"})
        )
        .is_err());
        // A document written before a model existed still reads.
        assert_eq!(
            serde_json::from_value::<SavedRoute>(serde_json::json!({"route": 4}))
                .unwrap()
                .model,
            None
        );
    }
}
