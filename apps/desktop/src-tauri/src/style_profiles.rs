//! Explicit, versioned personal presets. Profile text never becomes model policy.
use crate::composition_request::ComposeOptions;
use jargon_compose::{
    EffectiveStyle, Format, Intent, Length, Level, Perspective, RuleRef, RuleSource, Tone,
};
use jargon_vault::{DocumentChange, DocumentKind, Preferences, Vault};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
const DOCUMENT: &str = "9ac07c52-04f1-458f-b856-e7f12ee3e34a";
const MAX_VERSIONS: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ProfileScope {
    Personal {},
    Domain { name: String },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ProfileValues {
    pub level: Level,
    pub perspective: Perspective,
    /// The saved custom role this profile selects when `perspective` is Custom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_role_id: Option<String>,
    pub intent: Intent,
    pub tone: Tone,
    pub format: Format,
    pub length: Length,
    pub locale: String,
}
impl Default for ProfileValues {
    fn default() -> Self {
        Self {
            level: Level::Low,
            perspective: Perspective::Auto,
            custom_role_id: None,
            intent: Intent::FluentWriting,
            tone: Tone::Preserve,
            format: Format::Preserve,
            length: Length::Preserve,
            locale: "en-US".into(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ProfileDraft {
    pub name: String,
    pub scope: ProfileScope,
    pub values: ProfileValues,
    pub enabled: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ProfileVersion {
    pub id: String,
    pub revision: u32,
    pub draft: ProfileDraft,
    pub deleted: bool,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ProfileSnapshot {
    pub revision: u32,
    pub versions: Vec<ProfileVersion>,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ProfileCommand {
    Get {},
    Save {
        expected_revision: u32,
        id: Option<String>,
        expected_version: Option<u32>,
        draft: ProfileDraft,
    },
    Activate {
        expected_revision: u32,
        id: String,
        expected_version: u32,
    },
    Delete {
        expected_revision: u32,
        id: String,
        expected_version: u32,
    },
    Restore {
        expected_revision: u32,
        id: String,
        expected_version: u32,
        version: u32,
    },
    Reset {
        expected_revision: u32,
    },
}
#[derive(Clone, Debug, Serialize, JsonSchema, TS)]
pub struct ProfileReceipt {
    pub id: String,
    pub revision: u32,
    pub name: String,
    pub scope: ProfileScope,
}
#[derive(Clone, Debug, Serialize, JsonSchema, TS)]
pub struct ResolvedProfile {
    pub values: ProfileValues,
    pub style: EffectiveStyle,
    pub receipt: Option<ProfileReceipt>,
    pub intent_source: jargon_compose::IntentSource,
    /// The saved role text for a Custom perspective, resolved from preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_role: Option<jargon_compose::CustomRole>,
}

fn valid_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}
fn validate_draft(draft: &ProfileDraft) -> Result<(), String> {
    if !valid_text(&draft.name, 80) || !["en-US", "en-GB"].contains(&draft.values.locale.as_str()) {
        return Err("Use a bounded name and supported locale.".into());
    }
    if (draft.values.perspective == Perspective::Custom) != draft.values.custom_role_id.is_some()
        || draft.values.custom_role_id.as_ref().is_some_and(|id| {
            id.is_empty()
                || id.len() > 64
                || !id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
    {
        return Err("A custom-role profile must name exactly one saved custom role.".into());
    }
    if let ProfileScope::Domain { name } = &draft.scope {
        if !valid_text(name, 128) || name.trim() != name {
            return Err("Choose an explicit domain without leading or trailing spaces.".into());
        }
    }
    Ok(())
}
impl ProfileSnapshot {
    pub fn current(&self) -> Vec<&ProfileVersion> {
        let mut current = std::collections::BTreeMap::new();
        for version in &self.versions {
            current.insert(&version.id, version);
        }
        current.into_values().collect()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.versions.len() > MAX_VERSIONS
            || serde_json::to_vec(self)
                .map_err(|_| "Profile encoding failed.")?
                .len()
                > 60 * 1024
        {
            return Err("Profile history limit reached. Existing versions remain readable.".into());
        }
        let mut last = std::collections::BTreeMap::new();
        for version in &self.versions {
            validate_draft(&version.draft)?;
            if uuid::Uuid::parse_str(&version.id).is_err()
                || version.revision
                    != last
                        .get(&version.id)
                        .copied()
                        .unwrap_or(0u32)
                        .checked_add(1)
                        .ok_or("Profile version exhausted.")?
            {
                return Err("Profile version history is invalid.".into());
            }
            last.insert(version.id.clone(), version.revision);
        }
        let mut scopes = vec![];
        for version in self
            .current()
            .into_iter()
            .filter(|v| !v.deleted && v.draft.enabled)
        {
            if scopes.contains(&version.draft.scope) {
                return Err(
                    "Two profiles are active for the same scope. Choose one explicitly.".into(),
                );
            }
            scopes.push(version.draft.scope.clone());
        }
        Ok(())
    }
    fn find(&self, id: &str, revision: u32) -> Result<ProfileVersion, String> {
        self.current()
            .into_iter()
            .find(|v| v.id == id && v.revision == revision && !v.deleted)
            .cloned()
            .ok_or_else(|| "Profile changed. Refresh before editing.".into())
    }
    fn append(&mut self, mut version: ProfileVersion) -> Result<(), String> {
        version.revision = version
            .revision
            .checked_add(1)
            .ok_or("Profile version exhausted.")?;
        self.versions.push(version);
        Ok(())
    }
    pub fn change(&self, command: &ProfileCommand) -> Result<Self, String> {
        self.validate()?;
        match command {
            ProfileCommand::Get {} => Ok(self.clone()),
            ProfileCommand::Save {
                expected_revision,
                id,
                expected_version,
                draft,
            } => self.edit(*expected_revision, |next| {
                self.save(next, id.as_deref(), *expected_version, draft)
            }),
            ProfileCommand::Activate {
                expected_revision,
                id,
                expected_version,
            } => self.edit(*expected_revision, |next| {
                self.activate(next, id, *expected_version)
            }),
            ProfileCommand::Delete {
                expected_revision,
                id,
                expected_version,
            } => self.edit(*expected_revision, |next| {
                let mut value = self.find(id, *expected_version)?;
                value.deleted = true;
                value.draft.enabled = false;
                next.append(value)
            }),
            ProfileCommand::Restore {
                expected_revision,
                id,
                expected_version,
                version,
            } => self.edit(*expected_revision, |next| {
                let mut value = self.find(id, *expected_version)?;
                value.draft = self
                    .versions
                    .iter()
                    .find(|v| v.id == *id && v.revision == *version && !v.deleted)
                    .ok_or("That profile version is unavailable.")?
                    .draft
                    .clone();
                value.draft.enabled = false;
                next.append(value)
            }),
            ProfileCommand::Reset { expected_revision } => {
                self.edit(*expected_revision, |next| self.reset(next))
            }
        }
    }
    /// One edit against the exact revision the caller saw, validated before it is returned.
    fn edit(
        &self,
        expected: u32,
        apply: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<Self, String> {
        if expected != self.revision {
            return Err("Profiles changed. Refresh before saving.".into());
        }
        let mut next = self.clone();
        apply(&mut next)?;
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or("Profile revision exhausted.")?;
        next.validate()?;
        Ok(next)
    }
    fn save(
        &self,
        next: &mut Self,
        id: Option<&str>,
        expected_version: Option<u32>,
        draft: &ProfileDraft,
    ) -> Result<(), String> {
        validate_draft(draft)?;
        let version = match (id, expected_version) {
            (None, None) => ProfileVersion {
                id: uuid::Uuid::new_v4().to_string(),
                revision: 0,
                draft: draft.clone(),
                deleted: false,
            },
            (Some(id), Some(revision)) => {
                let mut value = self.find(id, revision)?;
                value.draft = draft.clone();
                value
            }
            _ => return Err("A profile edit requires its exact current version.".into()),
        };
        next.append(version)
    }
    fn activate(&self, next: &mut Self, id: &str, expected_version: u32) -> Result<(), String> {
        let mut selected = self.find(id, expected_version)?;
        for current in self.current().into_iter().filter(|v| {
            v.id != *id && !v.deleted && v.draft.enabled && v.draft.scope == selected.draft.scope
        }) {
            let mut value = current.clone();
            value.draft.enabled = false;
            next.append(value)?;
        }
        selected.draft.enabled = true;
        next.append(selected)
    }
    fn reset(&self, next: &mut Self) -> Result<(), String> {
        for current in self
            .current()
            .into_iter()
            .filter(|v| !v.deleted && v.draft.enabled)
        {
            let mut value = current.clone();
            value.draft.enabled = false;
            next.append(value)?;
        }
        next.append(ProfileVersion {
            id: uuid::Uuid::new_v4().to_string(),
            revision: 0,
            draft: ProfileDraft {
                name: "Neutral reset".into(),
                scope: ProfileScope::Personal {},
                values: ProfileValues::default(),
                enabled: true,
            },
            deleted: false,
        })
    }
}
/// Native-only admission captured before asynchronous work enters a queue.
/// The caller holds its authority mutex while checking and executing `run`.
pub struct ProfileAdmission(u32);
impl ProfileAdmission {
    pub fn new(generation: u32) -> Self {
        Self(generation)
    }
    pub fn run<T>(
        &self,
        coordinator: &crate::dictation::DictationCoordinator,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        coordinator.commit_if_generation(self.0, operation)
    }
}
pub struct ProfileRepository;
impl ProfileRepository {
    pub fn load(vault: &Vault) -> Result<ProfileSnapshot, String> {
        let Some(doc) = vault
            .get_document(DocumentKind::ApprovedRule, DOCUMENT)
            .map_err(|e| e.to_string())?
        else {
            return Ok(ProfileSnapshot::default());
        };
        if doc.schema_version != 1 {
            return Err("Unsupported profile schema.".into());
        }
        let snapshot: ProfileSnapshot =
            serde_json::from_value(doc.value).map_err(|_| "Profile document is invalid.")?;
        if u64::from(snapshot.revision) != doc.revision {
            return Err("Profile document revision is invalid.".into());
        }
        snapshot.validate()?;
        Ok(snapshot)
    }
    pub fn execute(vault: &mut Vault, command: &ProfileCommand) -> Result<ProfileSnapshot, String> {
        let before = Self::load(vault)?;
        if matches!(command, ProfileCommand::Get {}) {
            return Ok(before);
        }
        let next = before.change(command)?;
        vault
            .apply_documents(&[DocumentChange::Put {
                kind: DocumentKind::ApprovedRule,
                id: DOCUMENT.into(),
                expected_revision: (before.revision != 0).then_some(u64::from(before.revision)),
                schema_version: 1,
                value: serde_json::to_value(&next).map_err(|_| "Could not encode profiles.")?,
            }])
            .map_err(|e| e.to_string())?;
        Self::load(vault)
    }
}
/// Native callers supply the explicitly selected domain and session settings.
/// No foreground-app, employer, transcript or model inference chooses a scope.
/// Resolve freshly requested composition controls against the active profile.
pub fn resolve_compose_profile(
    snapshot: &ProfileSnapshot,
    domain: Option<&str>,
    preferences: &Preferences,
    options: &ComposeOptions,
    settings_revision: u32,
) -> Result<ResolvedProfile, String> {
    resolve_profiles(
        snapshot,
        domain,
        preferences,
        (!options.use_profile_style).then_some(options),
        settings_revision,
    )
}

pub fn resolve_profiles(
    snapshot: &ProfileSnapshot,
    domain: Option<&str>,
    preferences: &Preferences,
    session: Option<&ComposeOptions>,
    settings_revision: u32,
) -> Result<ResolvedProfile, String> {
    snapshot.validate()?;
    let current = snapshot.current();
    let personal = current.iter().find(|v| {
        !v.deleted && v.draft.enabled && matches!(v.draft.scope, ProfileScope::Personal {})
    });
    let scoped = current.iter().find(|v| {
        !v.deleted
            && v.draft.enabled
            && matches!(&v.draft.scope, ProfileScope::Domain { name } if Some(name.as_str()) == domain)
    });
    let selected = scoped.or(personal).copied();
    let values = if let Some(selected) = selected {
        selected.draft.values.clone()
    } else {
        ProfileValues {
            level: match preferences.enhancement_level {
                jargon_vault::EnhancementLevel::Low => Level::Low,
                jargon_vault::EnhancementLevel::Medium => Level::Medium,
                jargon_vault::EnhancementLevel::High => Level::High,
            },
            perspective: crate::composition_request::compose_perspective(preferences.perspective),
            custom_role_id: (preferences.perspective == jargon_vault::Perspective::Custom)
                .then(|| preferences.custom_role_id.clone())
                .flatten(),
            intent: preferences.output_intent,
            tone: preferences.tone,
            format: preferences.text_format,
            length: preferences.text_length,
            locale: preferences.locale.clone(),
        }
    };
    // A deleted role leaves the snapshot readable; composing with it is refused
    // by the compiler (InvalidPerspective) instead of silently using Auto.
    let custom_role = match (&values.perspective, &values.custom_role_id) {
        (Perspective::Custom, Some(id)) => preferences
            .custom_roles
            .iter()
            .find(|role| &role.id == id)
            .cloned(),
        _ => None,
    };
    let source = selected
        .map(|v| RuleRef {
            source: if matches!(v.draft.scope, ProfileScope::Personal {}) {
                RuleSource::PersonalDefault
            } else {
                RuleSource::SelectedProfile
            },
            id: v.id.clone(),
            revision: v.revision,
        })
        .unwrap_or(RuleRef {
            source: RuleSource::PersonalDefault,
            id: "personal-settings".into(),
            revision: settings_revision,
        });
    let mut result = ResolvedProfile {
        style: EffectiveStyle {
            tone: values.tone,
            format: values.format,
            length: values.length,
            locale: values.locale.clone(),
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        },
        values,
        receipt: selected.map(|v| ProfileReceipt {
            id: v.id.clone(),
            revision: v.revision,
            name: v.draft.name.clone(),
            scope: v.draft.scope.clone(),
        }),
        intent_source: if selected.is_some() {
            jargon_compose::IntentSource::SelectedProfile
        } else {
            jargon_compose::IntentSource::PersonalDefault
        },
        custom_role,
    };
    if let Some(session) = session {
        let source = RuleRef {
            source: RuleSource::Session,
            id: "selected-session-style".into(),
            revision: settings_revision,
        };
        result.values.intent = session.intent;
        result.values.tone = session.tone;
        result.values.format = session.format;
        result.values.length = session.length;
        result.values.locale = session.locale.clone();
        result.style = EffectiveStyle {
            tone: session.tone,
            format: session.format,
            length: session.length,
            locale: session.locale.clone(),
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        };
        result.intent_source = jargon_compose::IntentSource::Session;
    }
    Ok(result)
}
impl ResolvedProfile {
    pub fn apply(&self, request: &mut jargon_compose::ComposeRequestV1) {
        request.controls.level = self.values.level;
        request.controls.perspective = self.values.perspective;
        request.controls.custom_role = self.custom_role.clone();
        request.request.intent = self.values.intent;
        request.request.intent_source = self.intent_source;
        request.effective_style = self.style.clone();
    }
}

#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct ProfileReply {
    pub snapshot: ProfileSnapshot,
    pub resolved: ResolvedProfile,
}
pub fn decode_profile_command(payload: &str) -> Result<ProfileCommand, String> {
    crate::json_payload::decode_bounded(
        payload,
        16 * 1024,
        "Profile command exceeds its limit.".into(),
        "Unsupported profile command.".into(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn draft(name: &str, scope: ProfileScope) -> ProfileDraft {
        ProfileDraft {
            name: name.into(),
            scope,
            values: ProfileValues::default(),
            enabled: false,
        }
    }
    fn save(book: &ProfileSnapshot, draft: ProfileDraft) -> ProfileSnapshot {
        book.change(&ProfileCommand::Save {
            expected_revision: book.revision,
            id: None,
            expected_version: None,
            draft,
        })
        .unwrap()
    }
    fn activate(book: &ProfileSnapshot, id: &str) -> ProfileSnapshot {
        let v = book.current().into_iter().find(|v| v.id == id).unwrap();
        book.change(&ProfileCommand::Activate {
            expected_revision: book.revision,
            id: id.into(),
            expected_version: v.revision,
        })
        .unwrap()
    }
    #[test]
    fn explicit_activation_conflicts_domain_precedence_and_frozen_provenance() {
        let mut first = draft("Personal", ProfileScope::Personal {});
        first.values.tone = Tone::Warm;
        let book = save(&ProfileSnapshot::default(), first);
        let id = book.versions[0].id.clone();
        let book = activate(&book, &id);
        let mut duplicate = draft("Other", ProfileScope::Personal {});
        duplicate.enabled = true;
        assert!(book
            .change(&ProfileCommand::Save {
                expected_revision: book.revision,
                id: None,
                expected_version: None,
                draft: duplicate
            })
            .is_err());
        let mut domain = draft(
            "Medical",
            ProfileScope::Domain {
                name: "medicine".into(),
            },
        );
        domain.values.tone = Tone::Formal;
        domain.values.perspective = Perspective::Physician;
        let book = save(&book, domain);
        let scoped_id = book.versions.last().unwrap().id.clone();
        let book = activate(&book, &scoped_id);
        let prefs = Preferences::default();
        let personal = resolve_profiles(&book, None, &prefs, None, 1).unwrap();
        assert_eq!(personal.values.tone, Tone::Warm);
        let frozen = resolve_profiles(&book, Some("medicine"), &prefs, None, 1).unwrap();
        assert_eq!(frozen.values.tone, Tone::Formal);
        assert_eq!(frozen.receipt.as_ref().unwrap().id, scoped_id);
        let explicit = ComposeOptions {
            tone: Tone::Direct,
            ..ComposeOptions::default()
        };
        let resolved =
            resolve_profiles(&book, Some("medicine"), &prefs, Some(&explicit), 2).unwrap();
        assert_eq!(resolved.values.tone, Tone::Direct);
        assert_eq!(resolved.values.perspective, Perspective::Physician);
        assert_eq!(resolved.style.tone_source.source, RuleSource::Session);
        let reset = book
            .change(&ProfileCommand::Reset {
                expected_revision: book.revision,
            })
            .unwrap();
        let now = resolve_profiles(&reset, Some("medicine"), &prefs, None, 2).unwrap();
        assert_eq!(now.values, ProfileValues::default());
        assert_eq!(frozen.values.tone, Tone::Formal);
        assert_eq!(frozen.receipt.unwrap().id, scoped_id);
        assert!(reset
            .change(&ProfileCommand::Reset {
                expected_revision: book.revision
            })
            .is_err());
    }
    #[test]
    fn every_builtin_role_and_level_combination_is_typed_and_do_not_select_model_or_context() {
        for level in [Level::Low, Level::Medium, Level::High] {
            for perspective in [
                Perspective::Auto,
                Perspective::SoftwareEngineer,
                Perspective::Founder,
                Perspective::WebDesigner,
                Perspective::Marketer,
                Perspective::Physician,
                Perspective::Lawyer,
                Perspective::Researcher,
                Perspective::ProductManager,
                Perspective::Writer,
                Perspective::GameDeveloper,
                Perspective::AgenticEngineer,
                Perspective::SocialMediaCreator,
                Perspective::DataAnalyst,
                Perspective::DevopsEngineer,
                Perspective::AiVisualCreator,
                Perspective::SecurityEngineer,
            ] {
                let mut item = draft("Selected", ProfileScope::Personal {});
                item.enabled = true;
                item.values.level = level;
                item.values.perspective = perspective;
                let book = save(&ProfileSnapshot::default(), item);
                let resolved =
                    resolve_profiles(&book, None, &Preferences::default(), None, 1).unwrap();
                assert_eq!(resolved.values.level, level);
                assert_eq!(resolved.values.perspective, perspective);
                assert_eq!(resolved.receipt.unwrap().revision, 1);
            }
        }
        assert!(decode_profile_command(r#"{"kind":"save","expected_revision":0,"id":null,"expected_version":null,"draft":{"name":"Injected","scope":{"kind":"destination","name":"inferred employer"},"enabled":true,"values":{}}}"#).is_err());
    }
    #[test]
    fn applying_profile_preserves_request_identity_policy_connection_and_context() {
        let preferences = Preferences::default();
        let key = crate::composition_request::build_request;
        let mut request = key(
            &jargon_domain_key(),
            1,
            "Keep the stated tasks unchanged.".into(),
            &preferences,
            1,
            ComposeOptions::default(),
            jargon_compose::Connection {
                connection_profile_id: "explicit-local".into(),
                model_profile_revision: 1,
                tokenizer_revision: "fixture".into(),
                approved_origin: "http://127.0.0.1:8080".into(),
                credential_reference: None,
                route_consent_reference: "fixture".into(),
                context_tokens: 8192,
                output_tokens: 1024,
            },
            None,
            true,
            true,
        )
        .unwrap();
        let identity = request.identity.clone();
        let policy = request.policy.clone();
        let connection = serde_json::to_value(&request.connection).unwrap();
        let mut profile = draft("Engineer", ProfileScope::Personal {});
        profile.enabled = true;
        profile.values.level = Level::High;
        profile.values.perspective = Perspective::SoftwareEngineer;
        let book = save(&ProfileSnapshot::default(), profile);
        resolve_profiles(&book, None, &preferences, None, 1)
            .unwrap()
            .apply(&mut request);
        assert_eq!(request.identity, identity);
        assert_eq!(request.policy, policy);
        assert_eq!(
            serde_json::to_value(&request.connection).unwrap(),
            connection
        );
        assert_eq!(
            request.controls.context_scope,
            jargon_compose::ContextScope::Off
        );
        assert_eq!(
            request.controls.capability_mode,
            jargon_compose::CapabilityMode::Off
        );
        assert_eq!(request.request.text, "Keep the stated tasks unchanged.");
        assert!(request.request.exact_code_phrase && request.request.rewrite_expanded_prompt);
    }
    fn jargon_domain_key() -> crate::dictation::DictationKey {
        crate::dictation::DictationKey {
            session_id: "profile-fixture".into(),
            generation: 1,
            revision_id: 1,
        }
    }
    #[test]
    fn compose_options_admit_profile_defaults_only_until_explicit_session_override() {
        let mut profile = draft("Scoped prompt", ProfileScope::Personal {});
        profile.enabled = true;
        profile.values.intent = Intent::Prompt;
        profile.values.tone = Tone::Formal;
        profile.values.level = Level::High;
        profile.values.perspective = Perspective::SoftwareEngineer;
        let book = save(&ProfileSnapshot::default(), profile);
        let preferences = Preferences::default();
        // Exercise the renderer DTO compatibility default, not a hand-built bool.
        let mut options: ComposeOptions = serde_json::from_value(serde_json::json!({
            "intent": "fluent_writing", "tone": "warm", "format": "preserve",
            "length": "preserve", "locale": "en-US"
        }))
        .unwrap();
        assert!(options.use_profile_style);
        let inherited = resolve_compose_profile(&book, None, &preferences, &options, 42).unwrap();
        assert_eq!(inherited.values.intent, Intent::Prompt);
        assert_eq!(inherited.values.tone, Tone::Formal);
        assert_eq!(
            inherited.intent_source,
            jargon_compose::IntentSource::SelectedProfile
        );
        assert_eq!(inherited.style.tone_source.id, book.current()[0].id);
        options.use_profile_style = false;
        let explicit = resolve_compose_profile(&book, None, &preferences, &options, 42).unwrap();
        assert_eq!(explicit.values.intent, Intent::FluentWriting);
        assert_eq!(explicit.values.tone, Tone::Warm);
        assert_eq!(explicit.style.tone_source.source, RuleSource::Session);
        assert_eq!(explicit.style.tone_source.revision, 42);
        assert_eq!(
            explicit.intent_source,
            jargon_compose::IntentSource::Session
        );
        // A style override must not silently discard the separately selected level/personality.
        assert_eq!(explicit.values.level, Level::High);
        assert_eq!(explicit.values.perspective, Perspective::SoftwareEngineer);
    }
    #[test]
    fn every_builtin_role_profile_request_and_visible_receipts_preserve_expanded_tasks() {
        use crate::composition_contract::CompositionInput;
        use crate::composition_request::build_request;
        let body = "Review Friday's release. List the failing tests, preserve the 5 mg caveat, and ask before publishing. Do not send a message.";
        let preferences = Preferences::default();
        let mut count = 0;
        for level in [Level::Low, Level::Medium, Level::High] {
            for (perspective, visible) in [
                (Perspective::Auto, "auto"),
                (Perspective::SoftwareEngineer, "software engineer"),
                (Perspective::Founder, "founder"),
                (Perspective::WebDesigner, "designer"),
                (Perspective::Marketer, "marketer"),
                (Perspective::Physician, "physician"),
                (Perspective::Lawyer, "lawyer"),
                (Perspective::Researcher, "researcher"),
                (Perspective::ProductManager, "product manager"),
                (Perspective::Writer, "writer"),
                (Perspective::GameDeveloper, "game developer"),
                (Perspective::AgenticEngineer, "AI / agentic engineer"),
                (Perspective::SocialMediaCreator, "social media creator"),
                (Perspective::DataAnalyst, "data analyst"),
                (Perspective::DevopsEngineer, "DevOps / SRE"),
                (Perspective::AiVisualCreator, "AI image and video creator"),
                (Perspective::SecurityEngineer, "security engineer"),
            ] {
                let mut profile = draft(
                    "Reviewed work",
                    ProfileScope::Domain {
                        name: "work".into(),
                    },
                );
                profile.enabled = true;
                profile.values.level = level;
                profile.values.perspective = perspective;
                profile.values.intent = Intent::Prompt;
                let book = save(&ProfileSnapshot::default(), profile);
                let options = ComposeOptions::default();
                let resolved =
                    resolve_compose_profile(&book, Some("work"), &preferences, &options, 7)
                        .unwrap();
                let mut request = build_request(
                    &jargon_domain_key(),
                    1,
                    body.into(),
                    &preferences,
                    7,
                    options,
                    jargon_compose::Connection {
                        connection_profile_id: "explicit-local".into(),
                        model_profile_revision: 3,
                        tokenizer_revision: "fixture".into(),
                        approved_origin: "http://127.0.0.1:8080".into(),
                        credential_reference: None,
                        route_consent_reference: "fixture".into(),
                        context_tokens: 8192,
                        output_tokens: 1024,
                    },
                    None,
                    true,
                    true,
                )
                .unwrap();
                let identity = request.identity.clone();
                resolved.apply(&mut request);
                let mut input = CompositionInput::from_request(
                    &request,
                    "local endpoint".into(),
                    "fixture model".into(),
                    false,
                );
                input.profile = resolved.receipt;
                assert_eq!(request.identity, identity);
                assert_eq!(request.request.text, body);
                assert_eq!(request.request.original_revision_id, 1);
                assert!(
                    request.request.exact_code_phrase && request.request.rewrite_expanded_prompt
                );
                assert_eq!(request.request.intent, Intent::Prompt);
                assert_eq!(request.controls.level, level);
                assert_eq!(request.controls.perspective, perspective);
                assert_eq!(
                    request.controls.context_scope,
                    jargon_compose::ContextScope::Off
                );
                assert_eq!(
                    request.controls.capability_mode,
                    jargon_compose::CapabilityMode::Off
                );
                assert!(request.evidence.is_empty() && request.capabilities.is_empty());
                assert_eq!(request.connection.connection_profile_id, "explicit-local");
                assert_eq!(request.connection.model_profile_revision, 3);
                assert_eq!(input.baseline, body);
                assert_eq!(input.level, level);
                assert_eq!(input.perspective, visible);
                assert_eq!(input.route, "local endpoint");
                assert_eq!(input.model, "fixture model");
                let receipt = input.profile.as_ref().unwrap();
                assert_eq!(receipt.id, book.current()[0].id);
                assert_eq!(receipt.revision, book.current()[0].revision);
                assert_eq!(
                    receipt.scope,
                    ProfileScope::Domain {
                        name: "work".into()
                    }
                );
                // A future reset cannot mutate the frozen request or its displayed receipt.
                let frozen = serde_json::to_value(&input).unwrap();
                let reset = book
                    .change(&ProfileCommand::Reset {
                        expected_revision: book.revision,
                    })
                    .unwrap();
                let next = resolve_compose_profile(
                    &reset,
                    Some("work"),
                    &preferences,
                    &ComposeOptions::default(),
                    7,
                )
                .unwrap();
                assert_ne!(next.receipt.unwrap().id, receipt.id);
                assert_eq!(serde_json::to_value(&input).unwrap(), frozen);
                assert_eq!(request.request.text, body);
                count += 1;
            }
        }
        assert_eq!(count, 51);
    }
    #[test]
    fn queued_reads_mutations_and_reply_publication_cannot_adopt_post_purge_generation() {
        let mut coordinator = crate::dictation::DictationCoordinator::new();
        let read = ProfileAdmission::new(coordinator.snapshot().generation);
        let mutation = ProfileAdmission::new(coordinator.snapshot().generation);
        coordinator.dismiss().unwrap();
        let mut reads = 0;
        let mut writes = 0;
        assert!(read
            .run(&coordinator, || {
                reads += 1;
                Ok(())
            })
            .is_err());
        assert!(mutation
            .run(&coordinator, || {
                writes += 1;
                Ok(())
            })
            .is_err());
        assert_eq!((reads, writes), (0, 0));
        let admitted = ProfileAdmission::new(coordinator.snapshot().generation);
        admitted
            .run(&coordinator, || {
                writes += 1;
                Ok(())
            })
            .unwrap();
        coordinator.dismiss().unwrap();
        assert!(admitted
            .run(&coordinator, || {
                reads += 1;
                Ok(())
            })
            .is_err());
        assert_eq!((reads, writes), (0, 1));
    }
    #[test]
    fn encrypted_repository_versions_restore_delete_and_stale_cas() {
        use jargon_vault::{KeyStore, VaultKey, VaultResult};
        use std::cell::RefCell;
        #[derive(Default)]
        struct Keys(RefCell<Option<VaultKey>>);
        impl KeyStore for Keys {
            fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
                Ok(self.0.borrow().clone())
            }
            fn insert(&self, _: &str, key: &VaultKey) -> VaultResult<()> {
                *self.0.borrow_mut() = Some(key.clone());
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles");
        let id = uuid::Uuid::new_v4().to_string();
        let keys = Keys::default();
        let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
        let book = ProfileRepository::execute(
            &mut vault,
            &ProfileCommand::Save {
                expected_revision: 0,
                id: None,
                expected_version: None,
                draft: draft("Private profile marker", ProfileScope::Personal {}),
            },
        )
        .unwrap();
        let first = book.current()[0].clone();
        let mut edited = first.draft.clone();
        edited.values.tone = Tone::Formal;
        let command = ProfileCommand::Save {
            expected_revision: book.revision,
            id: Some(first.id.clone()),
            expected_version: Some(first.revision),
            draft: edited,
        };
        let book = ProfileRepository::execute(&mut vault, &command).unwrap();
        assert!(ProfileRepository::execute(&mut vault, &command).is_err());
        drop(vault);
        let mut vault = Vault::open(&path, &id, &keys).unwrap();
        assert_eq!(
            ProfileRepository::load(&vault).unwrap().revision,
            book.revision
        );
        let restored = ProfileRepository::execute(
            &mut vault,
            &ProfileCommand::Restore {
                expected_revision: book.revision,
                id: first.id.clone(),
                expected_version: 2,
                version: 1,
            },
        )
        .unwrap();
        assert_eq!(restored.current()[0].draft.values.tone, Tone::Preserve);
        assert!(!restored.current()[0].draft.enabled);
        let deleted = ProfileRepository::execute(
            &mut vault,
            &ProfileCommand::Delete {
                expected_revision: restored.revision,
                id: first.id,
                expected_version: 3,
            },
        )
        .unwrap();
        assert!(deleted.current()[0].deleted);
        assert_eq!(deleted.versions[0].draft.name, "Private profile marker");
        drop(vault);
        assert!(!std::fs::read(path)
            .unwrap()
            .windows(22)
            .any(|w| w == b"Private profile marker"));
    }
    fn role(id: &str, name: &str, prompt: &str) -> jargon_compose::CustomRole {
        jargon_compose::CustomRole {
            id: id.into(),
            name: name.into(),
            prompt: prompt.into(),
        }
    }
    fn prompt_system(preferences: &Preferences, resolved: &ResolvedProfile) -> String {
        struct Budget;
        impl jargon_compose::WireBudget for Budget {
            fn count_tokens(&self, _: &str, _: &str, _: &str, _: &str) -> Option<u32> {
                Some(1000)
            }
        }
        let mut request = crate::composition_request::build_request(
            &jargon_domain_key(),
            1,
            "Draft a prompt about the lease renewal.".into(),
            preferences,
            1,
            ComposeOptions {
                intent: Intent::Prompt,
                ..ComposeOptions::default()
            },
            jargon_compose::Connection {
                connection_profile_id: "explicit-local".into(),
                model_profile_revision: 1,
                tokenizer_revision: "fixture".into(),
                approved_origin: "http://127.0.0.1:8080".into(),
                credential_reference: None,
                route_consent_reference: "fixture".into(),
                context_tokens: 8192,
                output_tokens: 1024,
            },
            None,
            false,
            false,
        )
        .unwrap();
        resolved.apply(&mut request);
        // The Prompt hotkey's native entry forces Prompt intent after profiles.
        let mut entry = crate::session_entry::SessionEntry::default();
        entry.bind(
            &jargon_domain_key(),
            Some(crate::session_entry::ModeEntry::Prompt),
        );
        entry.apply_request(&jargon_domain_key(), &mut request);
        let identity = request.identity.clone();
        let policy = request.policy.clone();
        let jargon_compose::Compilation::Prepared(compiled) =
            jargon_compose::compile(request, &identity, &policy, &Budget).unwrap()
        else {
            panic!("expected a provider request")
        };
        compiled.policy().to_string()
    }
    #[test]
    fn prompt_hotkey_uses_selected_role_with_domain_then_personal_then_settings_precedence() {
        let preferences = Preferences {
            perspective: jargon_vault::Perspective::Custom,
            custom_role_id: Some("tax".into()),
            custom_roles: vec![
                role("tax", "Tax advisor", "Always name the tax year."),
                role("grant", "Grant writer", "Name the funder and deadline."),
            ],
            ..Preferences::default()
        };
        // Personal settings alone: the selected custom role reaches the system text.
        let empty = ProfileSnapshot::default();
        let settings = resolve_profiles(&empty, None, &preferences, None, 1).unwrap();
        assert_eq!(settings.values.perspective, Perspective::Custom);
        assert_eq!(settings.custom_role.as_ref().unwrap().id, "tax");
        let system = prompt_system(&preferences, &settings);
        assert!(system.starts_with(jargon_compose::POLICY));
        assert!(system.contains("Always name the tax year."));
        // A personal profile with a built-in role overrides personal settings.
        let mut personal = draft("Personal", ProfileScope::Personal {});
        personal.enabled = true;
        personal.values.perspective = Perspective::Lawyer;
        let book = save(&empty, personal);
        let personal = resolve_profiles(&book, None, &preferences, None, 1).unwrap();
        assert_eq!(personal.values.perspective, Perspective::Lawyer);
        assert!(personal.custom_role.is_none());
        let system = prompt_system(&preferences, &personal);
        assert!(system.ends_with(jargon_compose::builtin_role_brief(Perspective::Lawyer).unwrap()));
        assert!(!system.contains("Always name the tax year."));
        // An explicitly selected domain profile with another custom role wins.
        let mut domain = draft(
            "Grants",
            ProfileScope::Domain {
                name: "grants".into(),
            },
        );
        domain.enabled = true;
        domain.values.perspective = Perspective::Custom;
        domain.values.custom_role_id = Some("grant".into());
        let book = save(&book, domain);
        let scoped = resolve_profiles(&book, Some("grants"), &preferences, None, 1).unwrap();
        assert_eq!(scoped.custom_role.as_ref().unwrap().name, "Grant writer");
        let system = prompt_system(&preferences, &scoped);
        assert!(system.contains("Name the funder and deadline."));
        assert!(!system.contains("Always name the tax year."));
        // A deleted role keeps the snapshot readable but the request is refused.
        let mut deleted = preferences.clone();
        deleted.custom_roles.retain(|r| r.id != "grant");
        let orphan = resolve_profiles(&book, Some("grants"), &deleted, None, 1).unwrap();
        assert_eq!(orphan.values.perspective, Perspective::Custom);
        assert!(orphan.custom_role.is_none());
        let mut request = crate::composition_request::build_request(
            &jargon_domain_key(),
            1,
            "Draft a grant prompt.".into(),
            &deleted,
            1,
            ComposeOptions {
                intent: Intent::Prompt,
                ..ComposeOptions::default()
            },
            jargon_compose::Connection {
                connection_profile_id: "explicit-local".into(),
                model_profile_revision: 1,
                tokenizer_revision: "fixture".into(),
                approved_origin: "http://127.0.0.1:8080".into(),
                credential_reference: None,
                route_consent_reference: "fixture".into(),
                context_tokens: 8192,
                output_tokens: 1024,
            },
            None,
            false,
            false,
        )
        .unwrap();
        orphan.apply(&mut request);
        // Fluent writing still composes; only the Prompt hotkey needs the role.
        assert_eq!(request.request.intent, Intent::FluentWriting);
        let fluent = request.clone();
        request.request.intent = Intent::Prompt;
        let identity = request.identity.clone();
        let policy = request.policy.clone();
        struct Budget;
        impl jargon_compose::WireBudget for Budget {
            fn count_tokens(&self, _: &str, _: &str, _: &str, _: &str) -> Option<u32> {
                Some(1000)
            }
        }
        assert_eq!(
            jargon_compose::compile(request, &identity, &policy, &Budget).err(),
            Some(jargon_compose::CompileError::InvalidPerspective)
        );
        assert!(jargon_compose::compile(fluent, &identity, &policy, &Budget).is_ok());
        // A custom profile must name exactly one role.
        let mut invalid = draft("Invalid", ProfileScope::Personal {});
        invalid.values.perspective = Perspective::Custom;
        assert!(book
            .change(&ProfileCommand::Save {
                expected_revision: book.revision,
                id: None,
                expected_version: None,
                draft: invalid,
            })
            .is_err());
    }
}
