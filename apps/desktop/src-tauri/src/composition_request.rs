//! Deterministic bridge from native settings and mapping receipts to compiler input.
use crate::dictation::DictationKey;
use jargon_compose::*;
use jargon_mappings::{ResolveResult, VersionRef};
use jargon_vault::{EnhancementLevel, Preferences};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ComposeOptions {
    #[serde(default = "profile_style_default")]
    pub use_profile_style: bool,
    pub intent: Intent,
    pub tone: Tone,
    pub format: Format,
    pub length: Length,
    pub locale: String,
}
fn profile_style_default() -> bool {
    true
}
impl Default for ComposeOptions {
    fn default() -> Self {
        Self {
            use_profile_style: true,
            intent: Intent::FluentWriting,
            tone: Tone::Preserve,
            format: Format::Preserve,
            length: Length::Preserve,
            locale: "en-US".into(),
        }
    }
}
impl From<&Preferences> for ComposeOptions {
    fn from(p: &Preferences) -> Self {
        Self {
            use_profile_style: true,
            intent: p.output_intent,
            tone: p.tone,
            format: p.text_format,
            length: p.text_length,
            locale: p.locale.clone(),
        }
    }
}
fn reference(value: &VersionRef) -> Result<MappingRef, String> {
    Ok(MappingRef {
        mapping_id: value.mapping_id.clone(),
        version: value
            .revision
            .try_into()
            .map_err(|_| "Mapping revision exceeds the supported compiler range.")?,
    })
}
#[allow(clippy::too_many_arguments)]
pub fn build_request(
    key: &DictationKey,
    original_revision_id: u32,
    baseline: String,
    preferences: &Preferences,
    settings_revision: u64,
    options: ComposeOptions,
    connection: Connection,
    mappings: Option<&ResolveResult>,
    exact_phrase: bool,
    rewrite_phrase: bool,
) -> Result<ComposeRequestV1, String> {
    if preferences.style_rules.iter().any(|r| r.enabled) {
        return Err("Convert saved free-text style rules to the structured style controls before composing.".into());
    }
    let revision = u32::try_from(settings_revision)
        .map_err(|_| "Restart Jargon before changing composition settings again.")?;
    let source = RuleRef {
        source: RuleSource::Session,
        id: "selected-session-style".into(),
        revision,
    };
    let mut definitions = Vec::new();
    let mut protected_spans = Vec::new();
    if let Some(mappings) = mappings {
        if mappings.mapped_text != baseline {
            return Err("Mapping evidence no longer matches this draft.".into());
        }
        for entry in &mappings.meaning_evidence {
            let reference = reference(&entry.version)?;
            if definitions
                .iter()
                .any(|d: &Definition| d.reference == reference)
            {
                continue;
            }
            definitions.push(Definition {
                reference,
                definition: entry.definition.clone(),
                examples: vec![],
                counterexamples: vec![],
                domain: entry.applicability.clone(),
                provenance: entry.label.clone(),
            });
        }
        for entry in &mappings.applied {
            protected_spans.push(ProtectedSpan {
                reference: reference(&entry.version)?,
                original_start: entry
                    .original_range
                    .start
                    .try_into()
                    .map_err(|_| "Mapping span is too large.")?,
                original_end: entry
                    .original_range
                    .end
                    .try_into()
                    .map_err(|_| "Mapping span is too large.")?,
                baseline_start: entry
                    .mapped_range
                    .start
                    .try_into()
                    .map_err(|_| "Mapping span is too large.")?,
                baseline_end: entry
                    .mapped_range
                    .end
                    .try_into()
                    .map_err(|_| "Mapping span is too large.")?,
                exact_expansion: entry.exact_body.clone(),
            });
        }
    }
    Ok(ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: key.session_id.clone(),
            revision_id: key.revision_id,
            generation: key.generation,
            attempt_id: uuid::Uuid::new_v4().to_string(),
        },
        policy: PolicyStamp {
            built_in_policy_version: POLICY_VERSION.into(),
            perspective_policy_version: jargon_compose::PERSPECTIVE_POLICY_VERSION.into(),
            workspace_policy_digest: "personal".into(),
            consent_revision: 0,
        },
        request: Request {
            reply_task: None,
            original_revision_id,
            baseline_revision_id: key.revision_id,
            text: baseline,
            intent: options.intent,
            intent_source: IntentSource::Session,
            exact_code_phrase: exact_phrase,
            rewrite_expanded_prompt: rewrite_phrase,
            clarification: None,
        },
        controls: Controls {
            mode: Mode::Jargonize,
            literal: false,
            mappings_enabled: preferences.mappings_enabled,
            level: match preferences.enhancement_level {
                EnhancementLevel::Low => Level::Low,
                EnhancementLevel::Medium => Level::Medium,
                EnhancementLevel::High => Level::High,
            },
            perspective: compose_perspective(preferences.perspective),
            capability_mode: CapabilityMode::Off,
            context_scope: ContextScope::Off,
            custom_role: selected_custom_role(preferences)?,
        },
        effective_style: EffectiveStyle {
            tone: options.tone,
            format: options.format,
            length: options.length,
            locale: options.locale,
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        },
        definitions,
        protected_spans,
        evidence: vec![],
        capabilities: vec![],
        connection,
    })
}
/// The one mirror from the stored preference enum to the compose contract enum.
pub fn compose_perspective(perspective: jargon_vault::Perspective) -> Perspective {
    match perspective {
        jargon_vault::Perspective::Auto => Perspective::Auto,
        jargon_vault::Perspective::SoftwareEngineer => Perspective::SoftwareEngineer,
        jargon_vault::Perspective::Founder => Perspective::Founder,
        jargon_vault::Perspective::WebDesigner => Perspective::WebDesigner,
        jargon_vault::Perspective::Marketer => Perspective::Marketer,
        jargon_vault::Perspective::Physician => Perspective::Physician,
        jargon_vault::Perspective::Lawyer => Perspective::Lawyer,
        jargon_vault::Perspective::Researcher => Perspective::Researcher,
        jargon_vault::Perspective::ProductManager => Perspective::ProductManager,
        jargon_vault::Perspective::Writer => Perspective::Writer,
        jargon_vault::Perspective::GameDeveloper => Perspective::GameDeveloper,
        jargon_vault::Perspective::AgenticEngineer => Perspective::AgenticEngineer,
        jargon_vault::Perspective::SocialMediaCreator => Perspective::SocialMediaCreator,
        jargon_vault::Perspective::DataAnalyst => Perspective::DataAnalyst,
        jargon_vault::Perspective::DevopsEngineer => Perspective::DevopsEngineer,
        jargon_vault::Perspective::AiVisualCreator => Perspective::AiVisualCreator,
        jargon_vault::Perspective::SecurityEngineer => Perspective::SecurityEngineer,
        jargon_vault::Perspective::Custom => Perspective::Custom,
    }
}
/// The saved custom role the personal settings select. A Custom selection whose
/// role is missing fails visibly instead of silently falling back to Auto.
pub fn selected_custom_role(
    preferences: &Preferences,
) -> Result<Option<jargon_compose::CustomRole>, String> {
    if preferences.perspective != jargon_vault::Perspective::Custom {
        return Ok(None);
    }
    preferences
        .selected_custom_role()
        .cloned()
        .map(Some)
        .ok_or_else(|| {
            "The selected custom role no longer exists. Choose a role in Settings.".into()
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_builtin_role_setting_combination_preserves_intent_and_explicit_context_off() {
        for level in [
            EnhancementLevel::Low,
            EnhancementLevel::Medium,
            EnhancementLevel::High,
        ] {
            for perspective in [
                jargon_vault::Perspective::Auto,
                jargon_vault::Perspective::SoftwareEngineer,
                jargon_vault::Perspective::Founder,
                jargon_vault::Perspective::WebDesigner,
                jargon_vault::Perspective::Marketer,
                jargon_vault::Perspective::Physician,
                jargon_vault::Perspective::Lawyer,
                jargon_vault::Perspective::Researcher,
                jargon_vault::Perspective::ProductManager,
                jargon_vault::Perspective::Writer,
                jargon_vault::Perspective::GameDeveloper,
                jargon_vault::Perspective::AgenticEngineer,
                jargon_vault::Perspective::SocialMediaCreator,
                jargon_vault::Perspective::DataAnalyst,
                jargon_vault::Perspective::DevopsEngineer,
                jargon_vault::Perspective::AiVisualCreator,
                jargon_vault::Perspective::SecurityEngineer,
            ] {
                let preferences = Preferences {
                    enhancement_level: level,
                    perspective,
                    ..Preferences::default()
                };
                let connection = Connection {
                    connection_profile_id: "test".into(),
                    model_profile_revision: 1,
                    tokenizer_revision: "test".into(),
                    approved_origin: "http://127.0.0.1:8080".into(),
                    credential_reference: None,
                    route_consent_reference: "fixture".into(),
                    context_tokens: 8192,
                    output_tokens: 1024,
                };
                let request = build_request(
                    &DictationKey {
                        session_id: "fixture".into(),
                        generation: 1,
                        revision_id: 3,
                    },
                    2,
                    "Keep the caveat and 5 mg.".into(),
                    &preferences,
                    4,
                    ComposeOptions {
                        intent: Intent::Prompt,
                        ..ComposeOptions::default()
                    },
                    connection,
                    None,
                    false,
                    false,
                )
                .unwrap();
                assert_eq!(
                    serde_json::to_value(request.controls.level).unwrap(),
                    serde_json::to_value(level).unwrap()
                );
                assert_eq!(
                    serde_json::to_value(request.controls.perspective).unwrap(),
                    serde_json::to_value(perspective).unwrap()
                );
                assert_eq!(request.request.original_revision_id, 2);
                assert_eq!(request.request.baseline_revision_id, 3);
                assert_eq!(request.request.text, "Keep the caveat and 5 mg.");
                assert_eq!(request.request.intent, Intent::Prompt);
                assert_eq!(request.controls.context_scope, ContextScope::Off);
                assert!(request.evidence.is_empty());
                assert!(request.capabilities.is_empty());
            }
        }
    }
    #[test]
    fn selected_custom_role_is_attached_and_a_missing_one_is_refused() {
        let mut preferences = Preferences {
            perspective: jargon_vault::Perspective::Custom,
            custom_role_id: Some("tax".into()),
            custom_roles: vec![jargon_compose::CustomRole {
                id: "tax".into(),
                name: "Tax advisor".into(),
                prompt: "Always name the tax year.".into(),
            }],
            ..Preferences::default()
        };
        let role = selected_custom_role(&preferences).unwrap().unwrap();
        assert_eq!(role.prompt, "Always name the tax year.");
        preferences.perspective = jargon_vault::Perspective::Lawyer;
        assert!(selected_custom_role(&preferences).unwrap().is_none());
        preferences.perspective = jargon_vault::Perspective::Custom;
        preferences.custom_roles.clear();
        assert!(selected_custom_role(&preferences).is_err());
    }
}
