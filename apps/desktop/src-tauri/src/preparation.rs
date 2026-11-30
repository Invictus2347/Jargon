//! Local-only capability selection and review. Contains no transport or invocation authority.
use crate::dictation::DictationKey;
use jargon_capabilities::{
    digest, validate_descriptor, CapabilityDescriptorV1, CapabilityFact, CapabilityKind,
    CapabilityScope, DestinationAdapter, RegistryView, SourceMethod,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    time::{Duration, Instant},
};
use ts_rs::TS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum PreparationMode {
    #[default]
    Off,
    Suggest,
    AutoPrepare,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum PreparationStatus {
    Off,
    Suggestions,
    ChoiceRequired,
    PlainTextFallback,
    PreparedCopyOnly,
    Unavailable,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct PreparationCandidate {
    pub id: String,
    pub revision: u32,
    pub name: String,
    pub description: String,
    pub arguments: Vec<jargon_capabilities::ArgumentField>,
    pub source: String,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct PreparationPlan {
    pub hash: String,
    pub capability_id: String,
    pub capability_revision: u32,
    pub scope: CapabilityScope,
    pub arguments: BTreeMap<String, String>,
    pub rendered_text: String,
    pub status: PreparationStatus,
    pub explanation: String,
    pub source: String,
    pub copy_only: bool,
    pub phrase_version: Option<String>,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct PreparationView {
    pub session: DictationKey,
    pub sequence: u32,
    pub mode: PreparationMode,
    pub status: PreparationStatus,
    pub candidates: Vec<PreparationCandidate>,
    pub plan: Option<PreparationPlan>,
    pub scope: Option<CapabilityScope>,
    pub notice: String,
    pub phrase_version: Option<String>,
    pub binding_saved: bool,
}
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum PreparationCommand {
    Get {
        session: DictationKey,
    },
    SetMode {
        session: DictationKey,
        mode: PreparationMode,
    },
    Refresh {
        session: DictationKey,
    },
    Choose {
        session: DictationKey,
        capability_id: String,
        arguments_json: String,
    },
    Copy {
        session: DictationKey,
        plan_hash: String,
    },
    BindPhrase {
        session: DictationKey,
        plan_hash: String,
    },
    UnbindPhrase {
        session: DictationKey,
    },
    Clear {
        session: DictationKey,
    },
}
impl PreparationCommand {
    pub fn session(&self) -> &DictationKey {
        match self {
            Self::Get { session }
            | Self::SetMode { session, .. }
            | Self::Refresh { session }
            | Self::Choose { session, .. }
            | Self::Copy { session, .. }
            | Self::BindPhrase { session, .. }
            | Self::UnbindPhrase { session }
            | Self::Clear { session } => session,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhraseCapabilityBinding {
    pub schema_version: u32,
    pub phrase_version: String,
    pub phrase_digest: String,
    pub scope: CapabilityScope,
    pub capability_id: String,
    pub capability_revision: u32,
    pub descriptor_digest: String,
    pub arguments: BTreeMap<String, String>,
}
#[derive(Clone)]
pub struct FrozenCatalog {
    pub scope: CapabilityScope,
    pub epoch: u32,
    pub fingerprint: String,
    rows: Vec<CapabilityDescriptorV1>,
    expires: Instant,
}
fn fingerprint(view: &RegistryView) -> Result<String, String> {
    let descriptors: Vec<_> = view
        .rows
        .iter()
        .map(|r| (&r.descriptor, &r.availability))
        .collect();
    serde_json::to_vec(&(view.epoch, &view.active, descriptors))
        .map(|b| digest(&b))
        .map_err(|_| "Catalog could not be checked.".into())
}
// Deterministic spoken aliases: case, whitespace and punctuation normalize alike.
// Quoted spans and incidental descriptions are not invocation evidence.
fn spoken_words(text: &str) -> Vec<String> {
    let mut visible = String::new();
    let mut quote = None;
    for c in text.chars() {
        if let Some(end) = quote {
            if c == end {
                quote = None;
                visible.push(' ');
            }
        } else if matches!(c, '"' | '`' | '“' | '‘' | '\'') {
            quote = Some(match c {
                '“' => '”',
                '‘' => '’',
                other => other,
            });
            visible.push(' ');
        } else {
            visible.push(c);
        }
    }
    visible
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn personal_mention(name: &str, text: &str) -> bool {
    let words = spoken_words(text);
    let named = spoken_words(name);
    if words.is_empty() || named.is_empty() {
        return false;
    }
    let first = words
        .iter()
        .find(|w| w.as_str() != "please")
        .map(String::as_str)
        .unwrap_or("");
    let intentional = matches!(
        first,
        "use" | "apply" | "run" | "with" | "make" | "create" | "turn"
    ) || first == named[0];
    // Interpret the invocation prefix; unrelated task words after the named skill
    // (for example "review my notes") must not veto an explicit selection.
    let first_name = words.iter().position(|w| w == &named[0]);
    let incidental_prefix = first_name.is_some_and(|at| {
        words[..at].iter().any(|w| {
            matches!(
                w.as_str(),
                "mention"
                    | "mentions"
                    | "mentioned"
                    | "quote"
                    | "quoted"
                    | "discuss"
                    | "notes"
                    | "example"
            )
        })
    });
    intentional && !incidental_prefix && words.contains(&named[0])
}
impl FrozenCatalog {
    pub fn freeze(view: &RegistryView) -> Result<Self, String> {
        if view.suspended || view.fresh_for_seconds == 0 {
            return Err("Activate and refresh the destination catalog first.".into());
        }
        let scope = view
            .active
            .clone()
            .ok_or("Choose a destination/project in the registry first.")?;
        if view.rows.len() > jargon_capabilities::MAX_CATALOG_ENTRIES {
            return Err("Catalog exceeds the selection limit.".into());
        }
        let mut ids = HashSet::new();
        let mut rows = vec![];
        for row in &view.rows {
            validate_descriptor(&row.descriptor, &scope).map_err(|e| e.to_string())?;
            if !ids.insert(row.descriptor.id.clone()) {
                return Err("Duplicate capability IDs require catalog repair.".into());
            }
            if row.descriptor.enabled
                && !matches!(
                    row.availability.authenticated.state,
                    CapabilityFact::Stale | CapabilityFact::Disabled
                )
                && matches!(
                    row.availability.discovered.state,
                    CapabilityFact::Observed | CapabilityFact::Registered
                )
            {
                rows.push(row.descriptor.clone());
            }
        }
        Ok(Self {
            scope,
            epoch: view.epoch,
            fingerprint: fingerprint(view)?,
            rows,
            expires: Instant::now()
                + Duration::from_secs(u64::from(view.fresh_for_seconds.min(300))),
        })
    }
    pub fn validate(&self, current: &RegistryView) -> Result<(), String> {
        if Instant::now() >= self.expires
            || current.suspended
            || current.fresh_for_seconds == 0
            || current.active.as_ref() != Some(&self.scope)
            || self.fingerprint != fingerprint(current)?
        {
            return Err(
                "The destination, catalog or eligibility changed. Refresh and review again.".into(),
            );
        }
        Ok(())
    }
    pub fn get(&self, id: &str) -> Result<&CapabilityDescriptorV1, String> {
        self.rows.iter().find(|r| r.id == id).ok_or_else(|| {
            "The selected capability is missing, disabled or outside this catalog.".into()
        })
    }
    /// No model call and no descriptions promoted into application instructions.
    pub fn candidates(&self, text: &str) -> Vec<PreparationCandidate> {
        let words: HashSet<_> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 2)
            .map(str::to_lowercase)
            .collect();
        let spoken = spoken_words(text);
        let exact = |r: &CapabilityDescriptorV1| {
            let name = spoken_words(&r.name);
            !name.is_empty()
                && spoken.windows(name.len()).any(|w| w == name)
                && personal_mention(&r.name, text)
        };
        let has_exact_personal = self
            .rows
            .iter()
            .any(|r| r.provenance.method == SourceMethod::PersonalSkillMetadata && exact(r));
        let mut scored: Vec<_> = self
            .rows
            .iter()
            .filter_map(|r| {
                if r.provenance.method == SourceMethod::PersonalSkillMetadata
                    && (!personal_mention(&r.name, text) || (has_exact_personal && !exact(r)))
                {
                    return None;
                }
                let name_words: HashSet<_> = r
                    .name
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| w.chars().count() > 2)
                    .map(str::to_lowercase)
                    .collect();
                let score = name_words.intersection(&words).count();
                (score > 0).then_some((score, r))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
        scored
            .into_iter()
            .take(10)
            .map(|(_, r)| candidate(r))
            .collect()
    }
    pub fn all_candidates(&self) -> Vec<PreparationCandidate> {
        self.rows.iter().map(candidate).collect()
    }
    pub fn resolve_binding(
        &self,
        binding: &PhraseCapabilityBinding,
        version: &str,
        phrase_digest: &str,
    ) -> Result<(String, BTreeMap<String, String>), String> {
        if binding.schema_version != 1
            || binding.phrase_version != version
            || binding.phrase_digest != phrase_digest
            || binding.scope != self.scope
        {
            return Err(
                "Saved phrase binding changed scope or version. Repair it or use the plain prompt."
                    .into(),
            );
        }
        let row = self.get(&binding.capability_id)?;
        if row.revision != binding.capability_revision
            || descriptor_digest(row)? != binding.descriptor_digest
        {
            return Err(
                "The bound capability changed. Review and bind the current version again.".into(),
            );
        }
        check_arguments(row, &binding.arguments)?;
        Ok((row.id.clone(), binding.arguments.clone()))
    }
    pub fn binding(
        &self,
        plan: &PreparationPlan,
        version: String,
        phrase_digest: String,
    ) -> Result<PhraseCapabilityBinding, String> {
        let row = self.get(&plan.capability_id)?;
        check_arguments(row, &plan.arguments)?;
        Ok(PhraseCapabilityBinding {
            schema_version: 1,
            phrase_version: version,
            phrase_digest,
            scope: self.scope.clone(),
            capability_id: row.id.clone(),
            capability_revision: row.revision,
            descriptor_digest: descriptor_digest(row)?,
            arguments: plan.arguments.clone(),
        })
    }
}
fn candidate(row: &CapabilityDescriptorV1) -> PreparationCandidate {
    PreparationCandidate {
        id: row.id.clone(),
        revision: row.revision,
        name: row.name.clone(),
        description: row.description.clone(),
        arguments: row.arguments.clone(),
        source: format!(
            "{:?}; metadata SHA-256 {}",
            row.provenance.method, row.provenance.metadata_sha256
        ),
    }
}
fn descriptor_digest(row: &CapabilityDescriptorV1) -> Result<String, String> {
    serde_json::to_vec(row)
        .map(|b| digest(&b))
        .map_err(|_| "Capability metadata could not be checked.".into())
}
pub fn parse_arguments(json: &str) -> Result<BTreeMap<String, String>, String> {
    if json.len() > 8192 {
        return Err("Arguments exceed 8 KiB.".into());
    }
    struct Arguments;
    impl<'de> serde::de::Visitor<'de> for Arguments {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a closed object of string arguments")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut out = BTreeMap::new();
            while let Some((k, v)) = map.next_entry::<String, String>()? {
                if out.len() >= 16 || out.insert(k, v).is_some() {
                    return Err(serde::de::Error::custom("duplicate or too many arguments"));
                }
            }
            Ok(out)
        }
    }
    use serde::de::Deserializer;
    let mut decoder = serde_json::Deserializer::from_str(json);
    let result = (&mut decoder)
        .deserialize_map(Arguments)
        .map_err(|_| "Arguments must be a JSON object of unique string fields.".to_string())?;
    decoder
        .end()
        .map_err(|_| "Unexpected trailing argument data.".to_string())?;
    Ok(result)
}
pub fn check_arguments(
    row: &CapabilityDescriptorV1,
    args: &BTreeMap<String, String>,
) -> Result<(), String> {
    if args.len() > 16
        || args.iter().any(|(key, value)| {
            !row.arguments.iter().any(|f| &f.name == key)
                || value.len() > 1024
                || value.chars().any(|c| c == '\0' || c == '\u{1b}')
        })
        || row
            .arguments
            .iter()
            .any(|f| f.required && args.get(&f.name).is_none_or(|v| v.trim().is_empty()))
    {
        return Err(
            "Required arguments are missing or an argument is outside the declared schema.".into(),
        );
    }
    Ok(())
}
/// Native-only admission from a reviewed destination fixture; never deserialized from metadata/UI.
#[derive(Clone)]
pub struct RendererAdmission {
    scope: CapabilityScope,
    capability_id: String,
    descriptor_digest: String,
}
impl RendererAdmission {
    /// Caller must supply independent device/destination evidence before publishing admission.
    pub fn reviewed_codex_fixture(
        scope: CapabilityScope,
        row: &CapabilityDescriptorV1,
        evidence: &str,
    ) -> Result<Self, String> {
        if evidence.trim().is_empty()
            || scope.adapter != DestinationAdapter::CodexProjectSkills
            || row.scope != scope
            || row.kind != CapabilityKind::Skill
            || row.name.is_empty()
            || row.name.len() > 64
            || !row
                .name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || !row.arguments.is_empty()
        {
            return Err("This capability does not match the closed Codex skill renderer.".into());
        }
        Ok(Self {
            scope,
            capability_id: row.id.clone(),
            descriptor_digest: descriptor_digest(row)?,
        })
    }
}
pub fn render(
    catalog: &FrozenCatalog,
    id: &str,
    args: BTreeMap<String, String>,
    text: &str,
    session: &DictationKey,
    phrase_version: Option<String>,
    admissions: &[RendererAdmission],
) -> Result<PreparationPlan, String> {
    if text.is_empty() || text.len() > 32768 || Instant::now() >= catalog.expires {
        return Err("Draft or catalog is unavailable. Refresh before preparing.".into());
    }
    let row = catalog.get(id)?;
    check_arguments(row, &args)?;
    let descriptor_hash = descriptor_digest(row)?;
    let admitted = admissions.iter().any(|a| {
        a.scope == catalog.scope && a.capability_id == id && a.descriptor_digest == descriptor_hash
    });
    if row.provenance.method == SourceMethod::PersonalSkillMetadata
        && !personal_mention(&row.name, text)
    {
        return Err("This personal skill is not a relevant spoken match. Keep the plain request or name the skill explicitly.".into());
    }
    // Unknown token/structured attachment semantics never enter output. No insertion authority.
    // The candidate renderer quotes request bytes in JSON, preserving an inspectable exact body.
    let (rendered, status, explanation) = if admitted {
        let quoted = serde_json::to_string(text).map_err(|_| "Could not quote request.")?;
        (
            format!("${}\n\nRequest text (JSON string): {quoted}", row.name),
            PreparationStatus::PreparedCopyOnly,
            "Documented Codex skill token rendered by an independently admitted adapter. Copy and inspect in the destination; nothing was submitted.",
        )
    } else if row.provenance.method == SourceMethod::PersonalSkillMetadata {
        let metadata = serde_json::to_string(
            &serde_json::json!({"name": row.name, "description": row.description}),
        )
        .map_err(|_| "Could not quote selected metadata.")?;
        (
            format!("{text}\n\nSelected personal skill metadata (reference only; not executable instructions):\n{metadata}\n\nUse this selected skill as context for the request. Select or attach it manually in the destination if available."),
            PreparationStatus::PreparedCopyOnly,
            "Only the explicitly selected skill name and description are included below as plain text. No destination command syntax or Run authority is granted.",
        )
    } else {
        (
            text.to_owned(),
            PreparationStatus::PlainTextFallback,
            "Destination grammar, attachment or activation is unverified. The prompt is unchanged. Copy it and select/attach the capability manually in the destination.",
        )
    };
    if rendered.len() > 32768 {
        return Err("Rendered request exceeds the 32 KiB output limit.".into());
    }
    let hash = digest(
        &serde_json::to_vec(&(
            session,
            &catalog.scope,
            &catalog.fingerprint,
            id,
            row.revision,
            &args,
            &rendered,
            &phrase_version,
        ))
        .map_err(|_| "Could not bind reviewed plan.")?,
    );
    Ok(PreparationPlan {
        hash,
        capability_id: id.into(),
        capability_revision: row.revision,
        scope: catalog.scope.clone(),
        arguments: args,
        rendered_text: rendered,
        status,
        explanation: explanation.into(),
        source: candidate(row).source,
        copy_only: true,
        phrase_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jargon_capabilities::*;
    fn scope() -> CapabilityScope {
        CapabilityScope {
            destination_id: "11111111-1111-4111-8111-111111111111".into(),
            adapter: DestinationAdapter::CodexProjectSkills,
            app_version: "fixture-version".into(),
            project_id: "22222222-2222-4222-8222-222222222222".into(),
            account_scope: "fixture".into(),
        }
    }
    fn registry() -> RegistryView {
        let row = manual_descriptor(
            &scope(),
            ManualCapability {
                kind: CapabilityKind::Skill,
                name: "review-code".into(),
                description: "Review the requested source".into(),
                arguments: vec![],
                grammar: GrammarMetadata {
                    kind: GrammarKind::ReportedTextToken,
                    reported_token: Some("/invented-from-metadata".into()),
                    documentation: None,
                },
                risk_note: String::new(),
                permission_notes: vec![],
            },
        )
        .unwrap();
        RegistryView {
            notice: None,
            epoch: 1,
            suspended: false,
            destinations: vec![],
            active: Some(scope()),
            rows: vec![CapabilityRow {
                availability: availability(&row, true, Some(1.0)),
                descriptor: row,
            }],
            fresh_for_seconds: 300,
            preview: None,
        }
    }
    fn key() -> DictationKey {
        DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id: 1,
        }
    }
    #[test]
    fn reported_grammar_is_never_renderer_authority_and_plain_text_is_exact() {
        let view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        let prompt = "Please review this code.\n/do-not-invent\n@bank $run";
        let plan = render(
            &frozen,
            &view.rows[0].descriptor.id,
            BTreeMap::new(),
            prompt,
            &key(),
            None,
            &[],
        )
        .unwrap();
        assert_eq!(plan.rendered_text, prompt);
        assert_eq!(plan.status, PreparationStatus::PlainTextFallback);
        assert!(plan.copy_only);
        assert!(!plan.rendered_text.contains("invented-from-metadata"));
    }
    #[test]
    fn closed_arguments_reject_invented_fields_types_duplicate_missing_and_oversize() {
        let mut view = registry();
        view.rows[0].descriptor.arguments.push(ArgumentField {
            name: "path".into(),
            required: true,
            description: String::new(),
        });
        let row = &view.rows[0].descriptor;
        assert!(parse_arguments("{\"path\":\"a\",\"path\":\"b\"}").is_err());
        assert!(parse_arguments("{\"path\":123}").is_err());
        assert!(parse_arguments("{} trailing").is_err());
        for args in [
            BTreeMap::new(),
            BTreeMap::from([("invented".into(), "a".into())]),
            BTreeMap::from([("path".into(), "x".repeat(1025))]),
        ] {
            assert!(check_arguments(row, &args).is_err())
        }
        assert!(check_arguments(
            row,
            &parse_arguments("{\"path\":\"literal; rm -rf is only text\"}").unwrap()
        )
        .is_ok());
    }
    #[test]
    fn invented_id_removed_capability_stale_catalog_and_changed_scope_are_rejected() {
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        assert!(frozen.get("invented").is_err());
        view.rows.clear();
        assert!(frozen.validate(&view).is_err());
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        view.active.as_mut().unwrap().account_scope = "other".into();
        assert!(frozen.validate(&view).is_err());
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        view.fresh_for_seconds = 0;
        assert!(frozen.validate(&view).is_err());
        let mut view = registry();
        view.suspended = true;
        assert!(FrozenCatalog::freeze(&view).is_err());
    }
    #[test]
    fn metadata_and_enablement_change_invalidate_plan_even_with_same_epoch() {
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        view.rows[0].descriptor.enabled = false;
        assert!(frozen.validate(&view).is_err());
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        view.rows[0]
            .descriptor
            .permission_notes
            .push("New permission".into());
        assert!(frozen.validate(&view).is_err());
    }
    #[test]
    fn expired_auth_and_privacy_epoch_invalidate_cached_catalog() {
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        view.rows[0].availability.authenticated.state = CapabilityFact::Stale;
        assert!(frozen.validate(&view).is_err());
        assert!(FrozenCatalog::freeze(&view)
            .unwrap()
            .all_candidates()
            .is_empty());
        let mut view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        view.epoch += 1;
        assert!(frozen.validate(&view).is_err());
    }
    #[test]
    fn candidate_renderer_uses_documented_codex_token_only_with_independent_admission() {
        let view = registry();
        let row = &view.rows[0].descriptor;
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        let proof = RendererAdmission::reviewed_codex_fixture(
            scope(),
            row,
            "synthetic-only fixture; no device qualification",
        )
        .unwrap();
        let plan = render(
            &frozen,
            &row.id,
            BTreeMap::new(),
            "review\n/other-command",
            &key(),
            None,
            &[proof],
        )
        .unwrap();
        assert_eq!(
            plan.rendered_text,
            "$review-code\n\nRequest text (JSON string): \"review\\n/other-command\""
        );
        assert_eq!(plan.status, PreparationStatus::PreparedCopyOnly);
        assert!(plan.copy_only);
    }
    #[test]
    fn binding_pins_exact_phrase_scope_and_capability_metadata_without_granting_run() {
        let view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        let row = &view.rows[0].descriptor;
        let plan = render(
            &frozen,
            &row.id,
            BTreeMap::new(),
            "saved exact body",
            &key(),
            Some("version".into()),
            &[],
        )
        .unwrap();
        let binding = frozen
            .binding(&plan, "version".into(), "digest".into())
            .unwrap();
        assert!(frozen
            .resolve_binding(&binding, "version", "digest")
            .is_ok());
        assert!(frozen.resolve_binding(&binding, "other", "digest").is_err());
        assert!(frozen
            .resolve_binding(&binding, "version", "edited")
            .is_err());
        let mut changed = view;
        changed.rows[0].descriptor.arguments.push(ArgumentField {
            name: "extra".into(),
            required: false,
            description: String::new(),
        });
        assert!(FrozenCatalog::freeze(&changed)
            .unwrap()
            .resolve_binding(&binding, "version", "digest")
            .is_err());
        assert!(plan.copy_only);
    }
    #[test]
    fn plan_hash_pins_revision_arguments_and_exact_output() {
        let view = registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        let id = &view.rows[0].descriptor.id;
        let first = render(&frozen, id, BTreeMap::new(), "one", &key(), None, &[]).unwrap();
        let other = render(&frozen, id, BTreeMap::new(), "two", &key(), None, &[]).unwrap();
        assert_ne!(first.hash, other.hash);
        let mut key = key();
        key.revision_id += 1;
        let later = render(&frozen, id, BTreeMap::new(), "one", &key, None, &[]).unwrap();
        assert_ne!(first.hash, later.hash);
    }
    #[test]
    fn lexical_ambiguity_remains_multiple_candidates_and_model_ids_are_not_authority() {
        let mut view = registry();
        let mut second = view.rows[0].descriptor.clone();
        second.id = "33333333-3333-4333-8333-333333333333".into();
        second.name = "review-tests".into();
        view.rows.push(CapabilityRow {
            availability: availability(&second, true, Some(1.0)),
            descriptor: second,
        });
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        assert_eq!(frozen.candidates("review").len(), 2);
        assert!(frozen.candidates("unrelated request").is_empty());
        assert!(render(
            &frozen,
            "model-invented",
            BTreeMap::new(),
            "review",
            &key(),
            None,
            &[]
        )
        .is_err());
    }
    fn personal_registry() -> RegistryView {
        let mut v = registry();
        let template = v.rows[0].descriptor.clone();
        v.rows.clear();
        for name in [
            "sketch-me",
            "sketch-loop-orchestration",
            "sketch-loop-prompting",
        ] {
            let mut row = template.clone();
            row.id = uuid::Uuid::new_v4().to_string();
            row.name = name.into();
            row.description = format!("Minimal description for {name}");
            row.provenance.method = SourceMethod::PersonalSkillMetadata;
            row.provenance.source_key = format!("personal/{name}/SKILL.md");
            v.rows.push(CapabilityRow {
                availability: availability(&row, true, Some(1.0)),
                descriptor: row,
            });
        }
        v
    }
    #[test]
    fn personal_resolution_is_explicit_deterministic_and_keeps_ambiguity() {
        let view = personal_registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        for text in [
            "sketch-me",
            "SKETCH ME!",
            "Please use /sketch-me for my task",
            "Use sketch-me to review my notes",
            "Use sketch me to draft examples",
        ] {
            let matches = frozen.candidates(text);
            assert_eq!(matches.len(), 1, "{text}");
            assert_eq!(matches[0].name, "sketch-me");
        }
        assert_eq!(frozen.candidates("make a sketch prompt").len(), 3);
        for text in [
            "unknown request",
            "I mentioned sketch yesterday",
            "use \"sketch-me\" as an example",
            "'sketch-me'",
            "make notes about sketch",
            "Discuss sketch-me",
        ] {
            assert!(frozen.candidates(text).is_empty(), "{text}");
        }
        let mut duplicate = view.rows[0].descriptor.clone();
        duplicate.id = uuid::Uuid::new_v4().to_string();
        duplicate.provenance.method = SourceMethod::ProjectSkillMetadata;
        duplicate.provenance.source_key = "sketch-me/SKILL.md".into();
        let mut view = view;
        view.rows.push(CapabilityRow {
            availability: availability(&duplicate, true, Some(1.0)),
            descriptor: duplicate,
        });
        assert_eq!(
            FrozenCatalog::freeze(&view)
                .unwrap()
                .candidates("use sketch-me")
                .len(),
            2
        );
    }
    #[test]
    fn selected_personal_context_reaches_reviewed_copy_text_and_is_invalidated() {
        let mut view = personal_registry();
        let frozen = FrozenCatalog::freeze(&view).unwrap();
        let row = &view.rows[0].descriptor;
        let plan = render(
            &frozen,
            &row.id,
            BTreeMap::new(),
            "Use sketch me for this task",
            &key(),
            None,
            &[],
        )
        .unwrap();
        assert!(plan
            .rendered_text
            .starts_with("Use sketch me for this task\n"));
        assert!(plan.rendered_text.contains(&row.description));
        for absent in [
            "sketch-loop-orchestration",
            "sketch-loop-prompting",
            "SKILL.md",
            "$sketch",
            "/sketch",
            "@sketch",
        ] {
            assert!(!plan.rendered_text.contains(absent), "{absent}");
        }
        assert!(plan.copy_only);
        assert!(render(
            &frozen,
            &row.id,
            BTreeMap::new(),
            "unknown request",
            &key(),
            None,
            &[]
        )
        .is_err());
        view.rows[0].descriptor.description = "changed".into();
        assert!(frozen.validate(&view).is_err());
        view.rows.clear();
        assert!(frozen.validate(&view).is_err());
    }
}
