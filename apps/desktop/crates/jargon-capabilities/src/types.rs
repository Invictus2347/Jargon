use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const MAX_ENTRIES: usize = 128;
pub const MAX_PERSONAL_ENTRIES: usize = 512;
pub const MAX_CATALOG_ENTRIES: usize = MAX_ENTRIES + MAX_PERSONAL_ENTRIES;
pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
pub const MAX_METADATA_BYTES: usize = 16 * 1024;
pub const FRESH_SECONDS: u32 = 300;
pub type Result<T> = std::result::Result<T, RegistryError>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum RegistryError {
    Invalid,
    TooLarge,
    Duplicate,
    ForeignScope,
    UnsupportedMetadata,
    UnsafeSource,
    SourceChanged,
    Cancelled,
    Expired,
    Conflict,
    Storage,
    Unavailable,
}
impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
 Self::Invalid=>"The capability metadata is invalid. Check the named fields.",
 Self::TooLarge=>"The catalog exceeds its bounded size. Import fewer entries.",
 Self::Duplicate=>"The catalog repeats an ID or source key. Resolve the duplicate first.",
 Self::ForeignScope=>"The catalog belongs to a different destination, project or account.",
 Self::UnsupportedMetadata=>"This metadata syntax is unsupported. Use reviewed JSON or the manual form.",
 Self::UnsafeSource=>"The selected source contains links, hidden entries or unsupported filesystem objects.",
 Self::SourceChanged=>"The source changed during reading. Refresh to try again.",
 Self::Cancelled=>"The registry operation was cancelled or superseded.",
 Self::Expired=>"The preview or catalog expired. Refresh before continuing.",
 Self::Conflict=>"The registry changed. Refresh and review the current version.",
 Self::Storage=>"Encrypted registry storage is unavailable. Reopen settings without replacing your vault.",
 Self::Unavailable=>"The selected source is unavailable. Choose a project or register metadata manually.",
 })
    }
}
impl std::error::Error for RegistryError {}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum DestinationAdapter {
    CodexProjectSkills,
    Manual,
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CapabilityScope {
    pub destination_id: String,
    pub adapter: DestinationAdapter,
    pub app_version: String,
    pub project_id: String,
    pub account_scope: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityKind {
    Skill,
    Plugin,
    Command,
    Resource,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum SourceMethod {
    Manual,
    Manifest,
    ProjectSkillMetadata,
    PersonalSkillMetadata,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CapabilityProvenance {
    pub method: SourceMethod,
    pub source_key: String,
    pub metadata_sha256: String,
    pub source_version: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum GrammarKind {
    Unknown,
    ReportedTextToken,
    ReportedStructuredMention,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct GrammarMetadata {
    pub kind: GrammarKind,
    pub reported_token: Option<String>,
    pub documentation: Option<String>,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ArgumentField {
    pub name: String,
    pub required: bool,
    pub description: String,
}
/// Closed argument metadata, deliberately not an executable arbitrary JSON schema.
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CapabilityDescriptorV1 {
    pub schema_version: u32,
    pub id: String,
    pub revision: u32,
    pub scope: CapabilityScope,
    pub kind: CapabilityKind,
    pub name: String,
    pub description: String,
    pub arguments: Vec<ArgumentField>,
    pub grammar: GrammarMetadata,
    pub provenance: CapabilityProvenance,
    pub risk_note: String,
    pub permission_notes: Vec<String>,
    pub enabled: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityFact {
    Observed,
    Registered,
    Unknown,
    Unsupported,
    Stale,
    Disabled,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct FactEvidence {
    pub state: CapabilityFact,
    pub checked_unix_ms: Option<f64>,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct CapabilityAvailability {
    pub discovered: FactEvidence,
    pub installed: FactEvidence,
    pub authenticated: FactEvidence,
    pub callable: FactEvidence,
    pub preparation: FactEvidence,
    pub reason: String,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct CapabilityRow {
    pub descriptor: CapabilityDescriptorV1,
    pub availability: CapabilityAvailability,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DestinationSetup {
    pub adapter: DestinationAdapter,
    pub label: String,
    pub app_version: String,
    pub account_scope: String,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct DestinationView {
    pub scope: CapabilityScope,
    pub label: String,
    pub project_label: String,
    pub revision: u32,
    pub discovery_enabled: bool,
    #[serde(default)]
    pub personal_discovery_enabled: bool,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DestinationRecord {
    pub scope: CapabilityScope,
    pub label: String,
    pub project_label: String,
    pub project_root: String,
    #[serde(default)]
    pub excluded_sources: Vec<String>,
    pub revision: u32,
    pub discovery_enabled: bool,
    #[serde(default)]
    pub personal_discovery_enabled: bool,
}
impl DestinationRecord {
    pub fn view(&self) -> DestinationView {
        DestinationView {
            scope: self.scope.clone(),
            label: self.label.clone(),
            project_label: self.project_label.clone(),
            revision: self.revision,
            discovery_enabled: self.discovery_enabled,
            personal_discovery_enabled: self.personal_discovery_enabled,
        }
    }
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ManualCapability {
    pub kind: CapabilityKind,
    pub name: String,
    pub description: String,
    pub arguments: Vec<ArgumentField>,
    pub grammar: GrammarMetadata,
    pub risk_note: String,
    pub permission_notes: Vec<String>,
}
#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CapabilityManifestV1 {
    pub schema_version: u32,
    pub scope: CapabilityScope,
    pub capabilities: Vec<CapabilityDescriptorV1>,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct CatalogPreview {
    pub token: String,
    pub scope: CapabilityScope,
    pub additions: Vec<CapabilityDescriptorV1>,
    pub expires_in_seconds: u32,
}
#[derive(Serialize, JsonSchema, TS)]
pub struct RegistryView {
    pub notice: Option<String>,
    pub epoch: u32,
    pub suspended: bool,
    pub destinations: Vec<DestinationView>,
    pub active: Option<CapabilityScope>,
    pub rows: Vec<CapabilityRow>,
    pub fresh_for_seconds: u32,
    pub preview: Option<CatalogPreview>,
}
#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum RegistryCommand {
    Open {},
    Get {},
    Close {},
    Cancel {},
    AddDestination {
        setup: DestinationSetup,
    },
    Activate {
        destination_id: String,
    },
    Refresh {
        destination_id: String,
    },
    SetDiscovery {
        destination_id: String,
        expected_revision: u32,
        enabled: bool,
    },
    SetPersonalDiscovery {
        destination_id: String,
        expected_revision: u32,
        enabled: bool,
    },
    RemoveDestination {
        destination_id: String,
        expected_revision: u32,
    },
    PreviewManual {
        destination_id: String,
        capability: ManualCapability,
    },
    PreviewManifest {
        destination_id: String,
    },
    Apply {
        token: String,
    },
    RemoveCapability {
        destination_id: String,
        capability_id: String,
        expected_revision: u32,
    },
}
