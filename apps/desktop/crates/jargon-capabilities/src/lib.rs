mod types;
pub use types::*;
mod discovery;
pub use discovery::{discover_project, metadata_stamp, picked_project, read_skill_for_review};
mod personal;
pub use personal::{discover_personal, PersonalScan};
mod repository;
pub use repository::RegistryRepository;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn identifier(s: &str) -> bool {
    uuid::Uuid::parse_str(s).is_ok()
}
fn bounded(s: &str, max: usize, empty: bool) -> bool {
    (empty || !s.trim().is_empty())
        && s.len() <= max
        && !s.chars().any(|c| c == '\0' || c == '\u{1b}')
}
pub fn validate_scope(s: &CapabilityScope) -> Result<()> {
    if !identifier(&s.destination_id)
        || !identifier(&s.project_id)
        || !bounded(&s.app_version, 128, false)
        || !bounded(&s.account_scope, 128, false)
    {
        return Err(RegistryError::Invalid);
    }
    Ok(())
}
pub fn validate_manual(m: &ManualCapability) -> Result<()> {
    if !bounded(&m.name, 128, false)
        || !bounded(&m.description, 1024, false)
        || !bounded(&m.risk_note, 512, true)
        || m.arguments.len() > 16
        || m.permission_notes.len() > 16
        || m.permission_notes.iter().any(|s| !bounded(s, 256, false))
    {
        return Err(RegistryError::Invalid);
    }
    let mut names = HashSet::new();
    for arg in &m.arguments {
        if !bounded(&arg.name, 64, false)
            || !arg
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
            || !bounded(&arg.description, 512, true)
            || !names.insert(&arg.name)
        {
            return Err(RegistryError::Invalid);
        }
    }
    match m.grammar.kind {
        GrammarKind::Unknown if m.grammar.reported_token.is_some() => {
            return Err(RegistryError::Invalid)
        }
        GrammarKind::ReportedTextToken | GrammarKind::ReportedStructuredMention
            if m.grammar
                .reported_token
                .as_ref()
                .is_none_or(|s| !bounded(s, 128, false) || s.chars().any(char::is_control)) =>
        {
            return Err(RegistryError::Invalid)
        }
        _ => {}
    }
    if m.grammar
        .documentation
        .as_ref()
        .is_some_and(|s| !bounded(s, 1024, false))
    {
        return Err(RegistryError::Invalid);
    }
    Ok(())
}
pub fn validate_descriptor(d: &CapabilityDescriptorV1, scope: &CapabilityScope) -> Result<()> {
    validate_scope(&d.scope)?;
    if &d.scope != scope {
        return Err(RegistryError::ForeignScope);
    }
    if d.schema_version != 1
        || d.revision == 0
        || !identifier(&d.id)
        || !bounded(&d.provenance.source_key, 256, false)
        || !bounded(&d.provenance.source_version, 128, false)
        || d.provenance.metadata_sha256.len() != 64
        || !d
            .provenance
            .metadata_sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit())
    {
        return Err(RegistryError::Invalid);
    }
    validate_manual(&ManualCapability {
        kind: d.kind,
        name: d.name.clone(),
        description: d.description.clone(),
        arguments: d.arguments.clone(),
        grammar: d.grammar.clone(),
        risk_note: d.risk_note.clone(),
        permission_notes: d.permission_notes.clone(),
    })
}
pub fn decode_manifest(
    bytes: &[u8],
    scope: &CapabilityScope,
) -> Result<Vec<CapabilityDescriptorV1>> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(RegistryError::TooLarge);
    }
    let m: CapabilityManifestV1 =
        serde_json::from_slice(bytes).map_err(|_| RegistryError::Invalid)?;
    if m.schema_version != 1 {
        return Err(RegistryError::Invalid);
    }
    if &m.scope != scope {
        return Err(RegistryError::ForeignScope);
    }
    if m.capabilities.len() > MAX_ENTRIES {
        return Err(RegistryError::TooLarge);
    }
    let mut ids = HashSet::new();
    let mut keys = HashSet::new();
    for d in &m.capabilities {
        validate_descriptor(d, scope)?;
        if !ids.insert(&d.id) || !keys.insert(&d.provenance.source_key) {
            return Err(RegistryError::Duplicate);
        }
    }
    Ok(m.capabilities)
}
pub fn manual_descriptor(
    scope: &CapabilityScope,
    m: ManualCapability,
) -> Result<CapabilityDescriptorV1> {
    validate_scope(scope)?;
    validate_manual(&m)?;
    let bytes = serde_json::to_vec(&m).map_err(|_| RegistryError::Invalid)?;
    let id = uuid::Uuid::new_v4().to_string();
    Ok(CapabilityDescriptorV1 {
        schema_version: 1,
        id: id.clone(),
        revision: 1,
        scope: scope.clone(),
        kind: m.kind,
        name: m.name,
        description: m.description,
        arguments: m.arguments,
        grammar: m.grammar,
        provenance: CapabilityProvenance {
            method: SourceMethod::Manual,
            source_key: id,
            metadata_sha256: digest(&bytes),
            source_version: "manual-v1".into(),
        },
        risk_note: m.risk_note,
        permission_notes: m.permission_notes,
        enabled: true,
    })
}
/// Status cannot be imported. No verified auth or invocation provider exists in this slice.
pub fn availability(
    d: &CapabilityDescriptorV1,
    fresh: bool,
    checked: Option<f64>,
) -> CapabilityAvailability {
    let observed = matches!(
        d.provenance.method,
        SourceMethod::ProjectSkillMetadata | SourceMethod::PersonalSkillMetadata
    );
    let state = if !d.enabled {
        CapabilityFact::Disabled
    } else if !fresh {
        CapabilityFact::Stale
    } else if observed {
        CapabilityFact::Observed
    } else {
        CapabilityFact::Registered
    };
    CapabilityAvailability{discovered:FactEvidence{state,checked_unix_ms:checked},installed:FactEvidence{state:CapabilityFact::Unknown,checked_unix_ms:None},authenticated:FactEvidence{state:CapabilityFact::Unknown,checked_unix_ms:None},callable:FactEvidence{state:CapabilityFact::Unsupported,checked_unix_ms:None},preparation:FactEvidence{state:CapabilityFact::Unsupported,checked_unix_ms:None},reason:"Metadata only. Destination authentication, enablement, invocation grammar and Run have not been verified.".into()}
}
