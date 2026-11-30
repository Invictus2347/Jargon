//! Native-only entry overrides, bound to a session across its draft revisions.
use crate::dictation::DictationKey;
use jargon_compose::{ComposeRequestV1, Intent, IntentSource};
use jargon_vault::{EnhancementLevel, Mode, Preferences};

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
    ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
pub enum ModeEntry {
    Plain,
    Prompt,
}
impl ModeEntry {
    pub fn apply_preferences(self, preferences: &mut Preferences) {
        preferences.mode = match self {
            Self::Plain => Mode::Dictate,
            Self::Prompt => Mode::Jargon,
        };
        if self == Self::Prompt {
            preferences.output_intent = Intent::Prompt;
            // Low only tidies wording, which keeps a described thing unnamed. The Prompt key
            // exists to supply the term of art, so it never runs below Medium.
            if preferences.enhancement_level == EnhancementLevel::Low {
                preferences.enhancement_level = EnhancementLevel::Medium;
            }
        }
    }
}
#[derive(Default)]
pub struct SessionEntry {
    binding: Option<(DictationKey, ModeEntry)>,
}
impl SessionEntry {
    pub fn bind(&mut self, key: &DictationKey, entry: Option<ModeEntry>) {
        self.binding = entry.map(|entry| (key.clone(), entry));
    }
    pub fn clear(&mut self) {
        self.binding = None;
    }
    fn entry(&self, key: &DictationKey) -> Option<ModeEntry> {
        self.binding
            .as_ref()
            .filter(|(bound, _)| {
                bound.session_id == key.session_id && bound.generation == key.generation
            })
            .map(|(_, entry)| *entry)
    }
    pub fn preferences(&self, key: &DictationKey, preferences: &Preferences) -> Preferences {
        let mut result = preferences.clone();
        if let Some(entry) = self.entry(key) {
            entry.apply_preferences(&mut result);
        }
        result
    }
    /// Apply after profile resolution so an active FluentWriting profile cannot
    /// defeat the explicit Prompt entry. Style and profile provenance stay intact.
    pub fn apply_request(&self, key: &DictationKey, request: &mut ComposeRequestV1) {
        if self.entry(key) == Some(ModeEntry::Prompt) {
            request.request.intent = Intent::Prompt;
            request.request.intent_source = IntentSource::Session;
        }
    }
}

/// Remembers the native session established by one physical hold press. The
/// action queue binds it after Start succeeds, before processing a quick release.
#[derive(Default)]
pub struct HeldSession {
    binding: Option<(u64, DictationKey)>,
}
impl HeldSession {
    pub fn clear(&mut self) {
        self.binding = None;
    }
    pub fn bind(&mut self, cycle: u64, key: Option<DictationKey>) {
        self.binding = key.map(|key| (cycle, key));
    }
    pub fn owns(&self, cycle: u64, key: &DictationKey) -> bool {
        self.binding.as_ref().is_some_and(|(bound_cycle, bound)| {
            *bound_cycle == cycle
                && bound.session_id == key.session_id
                && bound.generation == key.generation
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition_request::{build_request, ComposeOptions};
    use crate::style_profiles::{
        ProfileCommand, ProfileDraft, ProfileScope, ProfileSnapshot, ProfileValues,
    };
    fn key() -> DictationKey {
        DictationKey {
            session_id: "session-a".into(),
            generation: 2,
            revision_id: 1,
        }
    }
    #[test]
    fn prompt_entry_never_runs_below_medium_and_plain_keeps_the_saved_level() {
        let mut prompt = Preferences::default();
        ModeEntry::Prompt.apply_preferences(&mut prompt);
        assert_eq!(prompt.enhancement_level, EnhancementLevel::Medium);
        let mut high = Preferences {
            enhancement_level: EnhancementLevel::High,
            ..Default::default()
        };
        ModeEntry::Prompt.apply_preferences(&mut high);
        assert_eq!(high.enhancement_level, EnhancementLevel::High);
        let mut plain = Preferences::default();
        ModeEntry::Plain.apply_preferences(&mut plain);
        assert_eq!(plain.enhancement_level, EnhancementLevel::Low);
    }
    #[test]
    fn plain_and_prompt_preserve_preferences_and_bound_revision_identity() {
        let prefs = Preferences {
            mode: Mode::Jargon,
            mappings_enabled: true,
            ..Default::default()
        };
        let mut entry = SessionEntry::default();
        entry.bind(&key(), Some(ModeEntry::Plain));
        let plain = entry.preferences(&key(), &prefs);
        assert_eq!(plain.mode, Mode::Dictate);
        assert!(plain.mappings_enabled);
        assert_eq!(plain.output_intent, prefs.output_intent);
        let mut revised = key();
        revised.revision_id += 1;
        assert_eq!(entry.preferences(&revised, &prefs), plain);
        revised.generation += 1;
        assert_eq!(entry.preferences(&revised, &prefs), prefs);
        revised = key();
        revised.session_id = "another".into();
        assert_eq!(entry.preferences(&revised, &prefs), prefs);
        entry.bind(&key(), Some(ModeEntry::Prompt));
        let prompt = entry.preferences(&key(), &prefs);
        assert_eq!(prompt.output_intent, Intent::Prompt);
        assert_eq!(prefs.output_intent, Intent::FluentWriting);
        entry.clear();
        assert_eq!(entry.preferences(&key(), &prefs), prefs);
        entry.bind(&key(), None);
        assert_eq!(entry.preferences(&key(), &prefs), prefs);
    }
    #[test]
    fn prompt_overrides_fluent_profile_only_after_style_resolution() {
        for scope in [
            ProfileScope::Personal {},
            ProfileScope::Domain {
                name: "software".into(),
            },
        ] {
            let prefs = Preferences {
                mapping_domain: Some("software".into()),
                ..Default::default()
            };
            let mut request = build_request(
                &key(),
                1,
                "Keep the tasks.".into(),
                &prefs,
                1,
                ComposeOptions::default(),
                jargon_compose::Connection {
                    connection_profile_id: "local-fixture".into(),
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
            let book = ProfileSnapshot::default()
                .change(&ProfileCommand::Save {
                    expected_revision: 0,
                    id: None,
                    expected_version: None,
                    draft: ProfileDraft {
                        name: "Fluent personal".into(),
                        scope,
                        enabled: true,
                        values: ProfileValues {
                            intent: Intent::FluentWriting,
                            level: jargon_compose::Level::High,
                            perspective: jargon_compose::Perspective::SoftwareEngineer,
                            tone: jargon_compose::Tone::Warm,
                            ..Default::default()
                        },
                    },
                })
                .unwrap();
            let book_before = serde_json::to_value(&book).unwrap();
            let profile = crate::style_profiles::resolve_profiles(
                &book,
                prefs.mapping_domain.as_deref(),
                &prefs,
                None,
                1,
            )
            .unwrap();
            assert!(profile.receipt.is_some());
            profile.apply(&mut request);
            let before = request.clone();
            let mut entry = SessionEntry::default();
            entry.bind(&key(), Some(ModeEntry::Prompt));
            entry.apply_request(&key(), &mut request);
            let mut expected = before.clone();
            expected.request.intent = Intent::Prompt;
            expected.request.intent_source = IntentSource::Session;
            assert_eq!(
                serde_json::to_value(&request).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
            assert_eq!(serde_json::to_value(&book).unwrap(), book_before);
            entry.clear();
            let mut other = before.clone();
            entry.apply_request(&key(), &mut other);
            assert_eq!(
                serde_json::to_value(&other).unwrap(),
                serde_json::to_value(before).unwrap()
            );
        }
    }
    #[test]
    fn held_release_is_bound_to_successful_start_not_whichever_session_is_current() {
        let mut held = HeldSession::default();
        held.bind(7, Some(key()));
        assert!(held.owns(7, &key()));
        let mut next = key();
        next.revision_id += 1;
        assert!(held.owns(7, &next));
        next.generation += 1;
        assert!(!held.owns(7, &next));
        next = key();
        next.session_id = "tray-or-other-key".into();
        assert!(!held.owns(7, &next));
        assert!(!held.owns(8, &key()));
        held.clear();
        assert!(!held.owns(7, &key()));
        held.bind(9, None);
        assert!(!held.owns(9, &key()));
    }
    #[test]
    fn native_snapshot_receipt_survives_retry_and_clears_on_cancel_and_next_start() {
        use crate::dictation::{DictationCoordinator, DictationFault};
        let mut coordinator = DictationCoordinator::new();
        let key = coordinator
            .begin("prompt-session".into(), "fixture-model".into())
            .unwrap();
        coordinator
            .set_mode_entry(&key, Some(ModeEntry::Prompt))
            .unwrap();
        assert_eq!(coordinator.snapshot().mode_entry, Some(ModeEntry::Prompt));
        coordinator.fail(
            &key,
            DictationFault {
                code: "fixture".into(),
                message: "Synthetic failure".into(),
            },
        );
        coordinator.set_retry_available(true);
        let retry = coordinator.retry(&key).unwrap();
        assert_eq!(coordinator.snapshot().mode_entry, Some(ModeEntry::Prompt));
        coordinator.cancel(&retry).unwrap();
        assert_eq!(coordinator.snapshot().mode_entry, None);
        assert!(coordinator
            .set_mode_entry(&key, Some(ModeEntry::Prompt))
            .is_err());
        coordinator
            .begin("ordinary-session".into(), "fixture-model".into())
            .unwrap();
        assert_eq!(coordinator.snapshot().mode_entry, None);
        coordinator.dismiss().unwrap();
        assert_eq!(coordinator.snapshot().mode_entry, None);
    }
}
