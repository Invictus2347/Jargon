//! Deterministic personal mappings. No models, network, templates, or insertion authority.
mod invocation;
mod portability;
#[cfg(feature = "repository")]
mod repository;
mod resolver;
mod retrieval;
pub use invocation::*;
pub use portability::*;
#[cfg(feature = "repository")]
pub use repository::*;
pub use resolver::*;
pub use retrieval::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const SCHEMA_VERSION: u32 = 1;
pub const MAX_ENTRIES: usize = 2_000;
pub const MAX_BUNDLE_BYTES: usize = 16 * 1024 * 1024;
pub const NORMALIZATION_VERSION: &str =
    "nfc-17.0.0/full-default-casefold-16.0.0/graphemes-17.0.0/whitespace-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum MappingError {
    Invalid(String),
    Limit(String),
    Collision(Vec<String>),
    Conflict,
    Cancelled,
    Corrupt,
    #[cfg(feature = "repository")]
    Storage(String),
}
impl std::fmt::Display for MappingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(detail) | Self::Limit(detail) => f.write_str(detail),
            Self::Collision(names) => write!(f, "Already in use: {}.", names.join(", ")),
            Self::Conflict => f.write_str("This changed somewhere else. Reload and try again."),
            Self::Cancelled => f.write_str("Cancelled."),
            Self::Corrupt => f.write_str("The saved shortcuts could not be read."),
            #[cfg(feature = "repository")]
            Self::Storage(detail) => write!(f, "Could not save: {detail}"),
        }
    }
}
impl std::error::Error for MappingError {}
pub type MappingResult<T> = Result<T, MappingError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingKind {
    Phrase,
    Meaning,
    Instruction,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    Inline,
    EvidenceOnly,
    ExplicitWholeUtterance,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    Local,
    Draft,
    Revoked,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerScope {
    Personal,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Alias {
    pub text: String,
    pub case_sensitive: bool,
    /// Explicit authoring consent for an alias that covers an entire protected span.
    pub allow_protected_whole_span: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingExample {
    pub input: String,
    pub expected_output: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingDraft {
    pub label: String,
    pub aliases: Vec<Alias>,
    pub kind: MappingKind,
    pub activation: Activation,
    pub body: String,
    pub domain: Option<String>,
    pub locale: String,
    pub scope: OwnerScope,
    pub source: String,
    pub author: String,
    pub applicability: String,
    pub positive_examples: Vec<MappingExample>,
    pub negative_examples: Vec<MappingExample>,
    pub approval: Approval,
    pub enabled: bool,
}
impl MappingDraft {
    pub fn phrase(
        label: impl Into<String>,
        alias: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            aliases: vec![Alias {
                text: alias.into(),
                case_sensitive: false,
                allow_protected_whole_span: false,
            }],
            kind: MappingKind::Phrase,
            activation: Activation::Inline,
            body: body.into(),
            domain: None,
            locale: "en".into(),
            scope: OwnerScope::Personal,
            source: "personal".into(),
            author: "local user".into(),
            applicability: String::new(),
            positive_examples: vec![],
            negative_examples: vec![],
            approval: Approval::Local,
            enabled: true,
        }
    }
    pub fn validate(&self) -> MappingResult<()> {
        if self.label.trim().is_empty()
            || self.label.len() > 512
            || self.author.trim().is_empty()
            || self.locale.trim().is_empty()
        {
            return Err(MappingError::Invalid(
                "Label, author and locale are required; label must be at most 512 bytes".into(),
            ));
        }
        if self
            .domain
            .as_ref()
            .is_some_and(|v| v.trim().is_empty() || v.len() > 256)
        {
            return Err(MappingError::Invalid(
                "Domain must be a nonempty explicit label of at most 256 bytes".into(),
            ));
        }
        if self.aliases.is_empty()
            || self.aliases.len() > 20
            || self.body.is_empty()
            || self.body.len() > 8192
        {
            return Err(MappingError::Limit(
                "Use 1–20 aliases and a nonempty body up to 8 KiB".into(),
            ));
        }
        if !matches!(
            (self.kind, self.activation),
            (MappingKind::Phrase, Activation::Inline)
                | (MappingKind::Meaning, Activation::EvidenceOnly)
                | (MappingKind::Instruction, Activation::ExplicitWholeUtterance)
        ) {
            return Err(MappingError::Invalid(
                "Kind and activation do not agree".into(),
            ));
        }
        for (i, alias) in self.aliases.iter().enumerate() {
            if alias.text.trim().is_empty()
                || alias.text.chars().count() > 128
                || alias.text.trim() != alias.text
            {
                return Err(MappingError::Invalid(
                    "Aliases must contain 1–128 Unicode characters without surrounding whitespace"
                        .into(),
                ));
            }
            if self.aliases[..i]
                .iter()
                .any(|other| aliases_collide(alias, other))
            {
                return Err(MappingError::Invalid(
                    "Normalized aliases within an entry must be unique".into(),
                ));
            }
        }
        if serde_json::to_vec(self)
            .map_err(|_| MappingError::Corrupt)?
            .len()
            > 48 * 1024
        {
            return Err(MappingError::Limit(
                "Mapping metadata exceeds 48 KiB".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingVersion {
    pub schema_version: u32,
    pub mapping_id: String,
    pub version_id: String,
    pub revision: u64,
    pub digest: String,
    pub draft: MappingDraft,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_from: Vec<VersionRef>,
}
impl MappingVersion {
    pub fn create(mapping_id: String, revision: u64, draft: MappingDraft) -> MappingResult<Self> {
        draft.validate()?;
        if Uuid::parse_str(&mapping_id).is_err() || revision == 0 {
            return Err(MappingError::Invalid("Invalid mapping identity".into()));
        }
        let digest = digest(&draft)?;
        Ok(Self {
            schema_version: SCHEMA_VERSION,
            mapping_id,
            version_id: Uuid::new_v4().to_string(),
            revision,
            digest,
            draft,
            imported_from: vec![],
        })
    }
    pub fn reference(&self) -> VersionRef {
        VersionRef {
            mapping_id: self.mapping_id.clone(),
            version_id: self.version_id.clone(),
            revision: self.revision,
            digest: self.digest.clone(),
        }
    }
    pub fn validate(&self) -> MappingResult<()> {
        self.draft.validate()?;
        if self.imported_from.len() > 16 || self.imported_from.iter().any(|r| !valid_version_ref(r))
        {
            return Err(MappingError::Corrupt);
        }
        if self.schema_version != SCHEMA_VERSION
            || self.revision == 0
            || Uuid::parse_str(&self.mapping_id).is_err()
            || Uuid::parse_str(&self.version_id).is_err()
            || self.digest != digest(&self.draft)?
        {
            return Err(MappingError::Corrupt);
        }
        Ok(())
    }
}
fn digest(draft: &MappingDraft) -> MappingResult<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(draft).map_err(|_| MappingError::Corrupt)?)
    ))
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionRef {
    pub mapping_id: String,
    pub version_id: String,
    pub revision: u64,
    pub digest: String,
}
pub(crate) fn valid_version_ref(reference: &VersionRef) -> bool {
    Uuid::parse_str(&reference.mapping_id).is_ok()
        && Uuid::parse_str(&reference.version_id).is_ok()
        && reference.revision > 0
        && reference.digest.len() == 64
        && reference.digest.bytes().all(|b| b.is_ascii_hexdigit())
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryState {
    pub schema_version: u32,
    pub epoch: u64,
    pub entries: Vec<MappingVersion>,
}
impl LibraryState {
    pub fn empty() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            epoch: 0,
            entries: vec![],
        }
    }
    pub fn freeze(&self, domain: Option<&str>) -> MappingResult<FrozenLibrary> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(MappingError::Corrupt);
        }
        if self.entries.len() > MAX_ENTRIES
            || serde_json::to_vec(self)
                .map_err(|_| MappingError::Corrupt)?
                .len()
                > MAX_BUNDLE_BYTES
        {
            return Err(MappingError::Limit(
                "Library exceeds entry or bundle limit".into(),
            ));
        }
        let mut ids = std::collections::HashSet::new();
        for entry in &self.entries {
            entry.validate()?;
            if !ids.insert(&entry.mapping_id) {
                return Err(MappingError::Corrupt);
            }
        }
        Ok(FrozenLibrary {
            schema_version: SCHEMA_VERSION,
            epoch: self.epoch,
            domain: domain.map(str::to_owned),
            normalization_version: NORMALIZATION_VERSION.into(),
            versions: self
                .entries
                .iter()
                .filter(|v| {
                    v.draft.enabled
                        && v.draft.approval == Approval::Local
                        && (v.draft.locale == "en" || v.draft.locale.starts_with("en-"))
                        && (v.draft.domain.is_none() || v.draft.domain.as_deref() == domain)
                })
                .cloned()
                .collect(),
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthoringWarning {
    pub code: String,
    pub message: String,
}
pub fn authoring_warnings(draft: &MappingDraft, library: &LibraryState) -> Vec<AuthoringWarning> {
    let mut warnings = Vec::new();
    if draft.aliases.iter().any(|a| {
        ["a", "i", "it", "the", "yes", "no", "and", "hello", "thanks"]
            .contains(&normalize_alias(&a.text, false).as_str())
    }) {
        warnings.push(AuthoringWarning {
            code: "common_word".into(),
            message: "A common word can match ordinary dictation. Consider a distinctive trigger."
                .into(),
        });
    }
    if draft.kind == MappingKind::Meaning {
        warnings.push(AuthoringWarning { code: "semantic_unavailable".into(), message: "Meaning entries are evidence only. Semantic interpretation is not available in this resolver.".into() });
    }
    if draft.kind == MappingKind::Instruction {
        warnings.push(AuthoringWarning { code: "explicit_invocation".into(), message: "Instruction entries require the separate explicit invocation flow and always require review.".into() });
    }
    let body = normalize_alias(&draft.body, false);
    if draft
        .aliases
        .iter()
        .any(|a| body.contains(&normalize_alias(&a.text, false)))
        || library.entries.iter().any(|v| {
            v.draft
                .aliases
                .iter()
                .any(|a| body.contains(&normalize_alias(&a.text, false)))
        })
    {
        warnings.push(AuthoringWarning { code: "cycle_or_chain".into(), message: "The body contains a registered trigger. Expansions are literal and never run again.".into() });
    }
    if library.entries.iter().any(|v| {
        v.draft.domain != draft.domain
            && v.draft
                .aliases
                .iter()
                .any(|a| draft.aliases.iter().any(|b| aliases_collide(a, b)))
    }) {
        warnings.push(AuthoringWarning { code: "domain_shadow".into(), message: "This trigger also exists in another domain. A selected domain takes precedence over generic entries.".into() });
    }
    let aliases: Vec<String> = draft
        .aliases
        .iter()
        .map(|a| normalize_alias(&a.text, false))
        .collect();
    let others: Vec<String> = library
        .entries
        .iter()
        .flat_map(|v| &v.draft.aliases)
        .map(|a| normalize_alias(&a.text, false))
        .chain(aliases.iter().cloned())
        .collect();
    if aliases.iter().any(|a| {
        others
            .iter()
            .any(|b| a != b && (a.starts_with(&format!("{b} ")) || b.starts_with(&format!("{a} "))))
    }) {
        warnings.push(AuthoringWarning { code: "overlapping_alias".into(), message: "An alias overlaps a longer trigger. At the same starting position the longest eligible match wins.".into() });
    }
    warnings
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingPreviewRequest {
    pub mapping_id: Option<String>,
    pub draft: MappingDraft,
    pub input: String,
    pub domain: Option<String>,
    pub options: ResolveOptions,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingPreview {
    pub result: ResolveResult,
    pub warnings: Vec<AuthoringWarning>,
}
/// Editor examples and native capture share FrozenLibrary::resolve, with no alternate JS matcher.
pub fn preview(
    library: &LibraryState,
    request: MappingPreviewRequest,
) -> MappingResult<MappingPreview> {
    request.draft.validate()?;
    let mut overlay = library.clone();
    let (id, revision) = if let Some(id) = request.mapping_id {
        let existing = overlay
            .entries
            .iter()
            .find(|v| v.mapping_id == id)
            .ok_or(MappingError::Conflict)?;
        (
            id,
            existing
                .revision
                .checked_add(1)
                .ok_or(MappingError::Corrupt)?,
        )
    } else {
        (Uuid::new_v4().to_string(), 1)
    };
    overlay.entries.retain(|v| v.mapping_id != id);
    let warnings = authoring_warnings(&request.draft, &overlay);
    overlay
        .entries
        .push(MappingVersion::create(id, revision, request.draft)?);
    let result = overlay
        .freeze(request.domain.as_deref())?
        .resolve(&request.input, &request.options)?;
    Ok(MappingPreview { result, warnings })
}

#[cfg(test)]
mod tests;
