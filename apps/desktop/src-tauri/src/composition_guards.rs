//! Pure acceptance decisions shared by the native model lifecycle.
use crate::{composition_contract::ReviewData, dictation::DictationKey};
use jargon_compose::{Connection, Identity};
pub fn validate_review_authority(
    review: &ReviewData,
    connection: &Connection,
    settings_revision: u64,
    consent_revision: u32,
) -> Result<(), String> {
    if review.receipt.connection_profile_id != connection.connection_profile_id
        || review.receipt.model_profile_revision != connection.model_profile_revision
        || review.settings_revision != settings_revision
        || review.receipt.policy.consent_revision != consent_revision
    {
        Err("Model or settings changed. Recompose and review the new result.".into())
    } else {
        Ok(())
    }
}
pub fn validate_attempt_authority(
    request: &jargon_compose::ComposeRequestV1,
    connection: &Connection,
    frozen_settings_revision: u64,
    settings_revision: u64,
    consent_revision: u32,
) -> Result<(), String> {
    if frozen_settings_revision != settings_revision
        || request.policy.consent_revision != consent_revision
        || serde_json::to_value(&request.connection).ok() != serde_json::to_value(connection).ok()
    {
        Err("Settings, consent or connection changed. Prepare and review a new request.".into())
    } else {
        Ok(())
    }
}
pub fn accepts_completion(
    current: Option<&DictationKey>,
    completed: &DictationKey,
    active: Option<&Identity>,
    attempt: &str,
    cancelled: bool,
) -> bool {
    !cancelled
        && current == Some(completed)
        && active.is_some_and(|id| {
            id.session_id == completed.session_id
                && id.generation == completed.generation
                && id.revision_id == completed.revision_id
                && id.attempt_id == attempt
        })
}
pub fn needs_mapping_rebase(
    prior: Option<(bool, bool)>,
    has_initial_ledger: bool,
    captured_enabled: bool,
    enabled: bool,
) -> bool {
    prior.is_some_and(|(was_enabled, exact_phrase)| !exact_phrase && was_enabled != enabled)
        || (prior.is_none() && has_initial_ledger && captured_enabled != enabled)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completion_cannot_cross_edit_new_attempt_cancel_or_purge() {
        let key = DictationKey {
            session_id: "fixture".into(),
            generation: 4,
            revision_id: 2,
        };
        let id = Identity {
            schema_version: 1,
            session_id: key.session_id.clone(),
            generation: key.generation,
            revision_id: key.revision_id,
            attempt_id: "attempt".into(),
        };
        assert!(accepts_completion(
            Some(&key),
            &key,
            Some(&id),
            "attempt",
            false
        ));
        assert!(!accepts_completion(None, &key, Some(&id), "attempt", false));
        assert!(!accepts_completion(
            Some(&key),
            &key,
            None,
            "attempt",
            false
        ));
        assert!(!accepts_completion(
            Some(&key),
            &key,
            Some(&id),
            "old-attempt",
            false
        ));
        assert!(!accepts_completion(
            Some(&key),
            &key,
            Some(&id),
            "attempt",
            true
        ));
        let mut edited = key.clone();
        edited.revision_id += 1;
        assert!(!accepts_completion(
            Some(&edited),
            &key,
            Some(&id),
            "attempt",
            false
        ));
        let mut purged = key.clone();
        purged.generation += 1;
        assert!(!accepts_completion(
            Some(&purged),
            &key,
            Some(&id),
            "attempt",
            false
        ));
    }
    #[test]
    fn mapping_toggle_rebases_both_initial_and_recomposed_asr_but_not_explicit_phrase() {
        assert!(needs_mapping_rebase(None, true, true, false));
        assert!(needs_mapping_rebase(Some((true, false)), true, true, false));
        assert!(needs_mapping_rebase(
            Some((false, false)),
            false,
            false,
            true
        ));
        assert!(!needs_mapping_rebase(
            Some((true, true)),
            false,
            true,
            false
        ));
        assert!(!needs_mapping_rebase(None, false, true, false));
        assert!(!needs_mapping_rebase(Some((true, false)), true, true, true));
    }
    #[test]
    fn reviewed_output_and_choices_cannot_cross_profile_or_settings_revision() {
        use crate::composition_request::{build_request, ComposeOptions};
        use jargon_compose::*;
        struct Budget;
        impl WireBudget for Budget {
            fn count_tokens(&self, _: &str, _: &str, _: &str, _: &str) -> Option<u32> {
                Some(1000)
            }
        }
        let connection = Connection {
            connection_profile_id: "local".into(),
            model_profile_revision: 1,
            tokenizer_revision: "fixture".into(),
            approved_origin: "http://127.0.0.1:8080".into(),
            credential_reference: None,
            route_consent_reference: "fixture".into(),
            context_tokens: 8192,
            output_tokens: 1024,
        };
        let key = DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id: 1,
        };
        let request = build_request(
            &key,
            1,
            "Keep the caveat.".into(),
            &jargon_vault::Preferences::default(),
            4,
            ComposeOptions::default(),
            connection.clone(),
            None,
            false,
            false,
        )
        .unwrap();
        let id = request.identity.clone();
        let policy = request.policy.clone();
        let Compilation::Prepared(compiled) = compile(request, &id, &policy, &Budget).unwrap()
        else {
            panic!("prepared")
        };
        let validated=validate(&compiled,r#"{"status":"unchanged","reason_code":"already_clear","resolved_perspective":"neutral"}"#,&id,&policy,&NoCapabilities).unwrap();
        let mut review = ReviewData::from(validated);
        review.settings_revision = 4;
        assert!(validate_review_authority(&review, &connection, 4, 0).is_ok());
        assert!(validate_review_authority(&review, &connection, 5, 0).is_err());
        let mut changed = connection.clone();
        changed.model_profile_revision = 2;
        assert!(validate_review_authority(&review, &changed, 4, 0).is_err());
        changed = connection;
        changed.connection_profile_id = "new-consent".into();
        assert!(validate_review_authority(&review, &changed, 4, 0).is_err());
    }
}

/// A native-only pending value. A renderer ID can select it, never replace its body.
pub struct PendingSend<T> {
    id: String,
    value: Option<T>,
}
impl<T> PendingSend<T> {
    pub fn new(id: String, value: T) -> Self {
        Self {
            id,
            value: Some(value),
        }
    }
    pub fn take(&mut self, id: &str) -> Result<T, String> {
        if id != self.id {
            return Err("This preview was replaced.".into());
        }
        self.value
            .take()
            .ok_or_else(|| "This request was already sent or cancelled.".into())
    }
}
#[cfg(test)]
mod remote_tests {
    use super::*;
    use crate::composition_request::{build_request, ComposeOptions};
    #[test]
    fn native_send_slot_dispatches_exact_frozen_bytes_once_and_never_accepts_renderer_body() {
        let exact = br#"{"input":"synthetic private request"}"#.to_vec();
        let mut slot = PendingSend::new("native-preview".into(), exact.clone());
        assert!(slot.take("replaced-preview").is_err());
        let fixture_requests = vec![slot.take("native-preview").unwrap()];
        assert!(slot.take("native-preview").is_err());
        assert_eq!(fixture_requests, vec![exact]);
    }
    #[test]
    fn native_frozen_settings_and_actual_consent_are_independent_send_fences() {
        let key = DictationKey {
            session_id: "fixture".into(),
            generation: 7,
            revision_id: 3,
        };
        let connection = Connection {
            connection_profile_id: "explicit-profile".into(),
            model_profile_revision: 1,
            tokenizer_revision: "fixed".into(),
            approved_origin: "https://api.openai.com".into(),
            credential_reference: Some("owned".into()),
            route_consent_reference: "grant-nine".into(),
            context_tokens: 131072,
            output_tokens: 2048,
        };
        let mut request = build_request(
            &key,
            1,
            "Keep 5 mg, not 50 mg.".into(),
            &jargon_vault::Preferences::default(),
            41,
            ComposeOptions::default(),
            connection.clone(),
            None,
            false,
            false,
        )
        .unwrap();
        request.policy.consent_revision = 9;
        assert!(validate_attempt_authority(&request, &connection, 41, 41, 9).is_ok());
        assert!(validate_attempt_authority(&request, &connection, 41, 42, 9).is_err());
        assert!(validate_attempt_authority(&request, &connection, 41, 41, 10).is_err());
        assert!(validate_attempt_authority(&request, &connection, 41, 41, 0).is_err());
        for field in ["profile", "origin", "route", "budget"] {
            let mut changed = connection.clone();
            match field {
                "profile" => changed.connection_profile_id = "other".into(),
                "origin" => changed.approved_origin = "https://example.invalid".into(),
                "route" => changed.route_consent_reference = "regranted".into(),
                _ => changed.tokenizer_revision = "new".into(),
            }
            assert!(validate_attempt_authority(&request, &changed, 41, 41, 9).is_err());
        }
        assert!(!accepts_completion(
            Some(&key),
            &key,
            Some(&request.identity),
            &request.identity.attempt_id,
            true
        ));
        let mut edited = key.clone();
        edited.revision_id += 1;
        assert!(!accepts_completion(
            Some(&edited),
            &key,
            Some(&request.identity),
            &request.identity.attempt_id,
            false
        ));
    }
}
