use crate::*;
use jargon_vault::{DocumentChange, DocumentKind, StoredDocument, Vault};
use std::collections::{HashMap, HashSet};
fn decode<T: serde::de::DeserializeOwned>(d: StoredDocument) -> Result<T> {
    if d.schema_version != 1 {
        return Err(RegistryError::Storage);
    }
    serde_json::from_value(d.value).map_err(|_| RegistryError::Storage)
}
fn put<T: serde::Serialize>(
    kind: DocumentKind,
    id: String,
    revision: Option<u32>,
    value: &T,
) -> Result<DocumentChange> {
    Ok(DocumentChange::Put {
        kind,
        id,
        expected_revision: revision.map(u64::from),
        schema_version: 1,
        value: serde_json::to_value(value).map_err(|_| RegistryError::Invalid)?,
    })
}
fn apply(v: &mut Vault, changes: &[DocumentChange]) -> Result<()> {
    v.apply_documents(changes)
        .map_err(|_| RegistryError::Storage)?;
    Ok(())
}
pub struct RegistryRepository;
impl RegistryRepository {
    pub fn destinations(v: &Vault) -> Result<Vec<DestinationRecord>> {
        let docs = v
            .list_documents(DocumentKind::CapabilityDestination, 100, 0)
            .map_err(|_| RegistryError::Storage)?;
        if docs.len() > 16 {
            return Err(RegistryError::TooLarge);
        }
        docs.into_iter()
            .map(|d| {
                let revision = d.revision;
                let r: DestinationRecord = decode(d)?;
                validate_scope(&r.scope)?;
                if u64::from(r.revision) != revision {
                    return Err(RegistryError::Storage);
                }
                Ok(r)
            })
            .collect()
    }
    pub fn destination(v: &Vault, id: &str) -> Result<DestinationRecord> {
        if !identifier(id) {
            return Err(RegistryError::Invalid);
        }
        let d = v
            .get_document(DocumentKind::CapabilityDestination, id)
            .map_err(|_| RegistryError::Storage)?
            .ok_or(RegistryError::Unavailable)?;
        let revision = d.revision;
        let r: DestinationRecord = decode(d)?;
        validate_scope(&r.scope)?;
        if r.scope.destination_id != id || u64::from(r.revision) != revision {
            return Err(RegistryError::Storage);
        }
        Ok(r)
    }
    pub fn rows(v: &Vault, scope: &CapabilityScope) -> Result<Vec<CapabilityDescriptorV1>> {
        validate_scope(scope)?;
        let mut out = Vec::new();
        let mut offset = 0;
        loop {
            let docs = v
                .list_documents(DocumentKind::CapabilityDescriptor, 500, offset)
                .map_err(|_| RegistryError::Storage)?;
            let count = docs.len();
            for doc in docs {
                let stored_id = doc.id.clone();
                let stored_revision = doc.revision;
                let d: CapabilityDescriptorV1 = decode(doc)?;
                if stored_id != d.id || stored_revision != u64::from(d.revision) {
                    return Err(RegistryError::Storage);
                }
                if d.scope.destination_id == scope.destination_id {
                    validate_descriptor(&d, scope)?;
                    out.push(d);
                    let personal = out
                        .iter()
                        .filter(|r| r.provenance.method == SourceMethod::PersonalSkillMetadata)
                        .count();
                    if personal > MAX_PERSONAL_ENTRIES || out.len() - personal > MAX_ENTRIES {
                        return Err(RegistryError::TooLarge);
                    }
                }
            }
            if count < 500 {
                break;
            }
            offset += 500;
            if offset >= 10000 {
                return Err(RegistryError::TooLarge);
            }
        }
        Ok(out)
    }
    pub fn add(
        v: &mut Vault,
        setup: DestinationSetup,
        project: &std::path::Path,
    ) -> Result<DestinationRecord> {
        if Self::destinations(v)?.len() >= 16 {
            return Err(RegistryError::TooLarge);
        }
        let scope = CapabilityScope {
            destination_id: uuid::Uuid::new_v4().to_string(),
            project_id: uuid::Uuid::new_v4().to_string(),
            adapter: setup.adapter,
            app_version: setup.app_version,
            account_scope: setup.account_scope,
        };
        validate_scope(&scope)?;
        if !super::bounded(&setup.label, 128, false) {
            return Err(RegistryError::Invalid);
        }
        let project = picked_project(project)?;
        let root = project.to_str().ok_or(RegistryError::Invalid)?.to_string();
        // No implicit widening to another account or project. Duplicate exact registrations need repair.
        if Self::destinations(v)?.iter().any(|d| {
            d.scope.adapter == scope.adapter
                && d.project_root == root
                && d.scope.account_scope == scope.account_scope
        }) {
            return Err(RegistryError::Duplicate);
        }
        let record = DestinationRecord {
            scope,
            label: setup.label,
            project_label: project
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Selected project")
                .into(),
            project_root: root,
            excluded_sources: vec![],
            revision: 1,
            discovery_enabled: false,
            personal_discovery_enabled: false,
        };
        apply(
            v,
            &[put(
                DocumentKind::CapabilityDestination,
                record.scope.destination_id.clone(),
                None,
                &record,
            )?],
        )?;
        Ok(record)
    }
    pub fn set_discovery(
        v: &mut Vault,
        id: &str,
        expected: u32,
        enabled: bool,
    ) -> Result<DestinationRecord> {
        let mut d = Self::destination(v, id)?;
        if d.revision != expected {
            return Err(RegistryError::Conflict);
        }
        if enabled && d.scope.adapter != DestinationAdapter::CodexProjectSkills {
            return Err(RegistryError::Invalid);
        }
        d.revision = d.revision.checked_add(1).ok_or(RegistryError::TooLarge)?;
        d.discovery_enabled = enabled;
        apply(
            v,
            &[put(
                DocumentKind::CapabilityDestination,
                id.into(),
                Some(expected),
                &d,
            )?],
        )?;
        Ok(d)
    }
    pub fn set_personal_discovery(
        v: &mut Vault,
        id: &str,
        expected: u32,
        enabled: bool,
    ) -> Result<DestinationRecord> {
        let mut d = Self::destination(v, id)?;
        if d.revision != expected {
            return Err(RegistryError::Conflict);
        }
        d.revision = d.revision.checked_add(1).ok_or(RegistryError::TooLarge)?;
        d.personal_discovery_enabled = enabled;
        let mut changes = vec![put(
            DocumentKind::CapabilityDestination,
            id.into(),
            Some(expected),
            &d,
        )?];
        if !enabled {
            for row in Self::rows(v, &d.scope)?
                .into_iter()
                .filter(|r| r.provenance.method == SourceMethod::PersonalSkillMetadata)
            {
                changes.push(DocumentChange::Delete {
                    kind: DocumentKind::CapabilityDescriptor,
                    id: row.id,
                    expected_revision: u64::from(row.revision),
                });
            }
        }
        apply(v, &changes)?;
        Ok(d)
    }
    pub fn remove_destination(v: &mut Vault, id: &str, expected: u32) -> Result<()> {
        let d = Self::destination(v, id)?;
        if d.revision != expected {
            return Err(RegistryError::Conflict);
        }
        let mut changes = vec![DocumentChange::Delete {
            kind: DocumentKind::CapabilityDestination,
            id: id.into(),
            expected_revision: u64::from(expected),
        }];
        for row in Self::rows(v, &d.scope)? {
            changes.push(DocumentChange::Delete {
                kind: DocumentKind::CapabilityDescriptor,
                id: row.id,
                expected_revision: u64::from(row.revision),
            });
        }
        apply(v, &changes)
    }
    pub fn remove_row(v: &mut Vault, destination: &str, id: &str, expected: u32) -> Result<()> {
        let mut d = Self::destination(v, destination)?;
        let row = Self::rows(v, &d.scope)?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or(RegistryError::ForeignScope)?;
        if row.revision != expected {
            return Err(RegistryError::Conflict);
        }
        let mut changes = vec![DocumentChange::Delete {
            kind: DocumentKind::CapabilityDescriptor,
            id: id.into(),
            expected_revision: u64::from(expected),
        }];
        if matches!(
            row.provenance.method,
            SourceMethod::ProjectSkillMetadata | SourceMethod::PersonalSkillMetadata
        ) {
            if d.excluded_sources.len() >= MAX_CATALOG_ENTRIES {
                return Err(RegistryError::TooLarge);
            }
            d.excluded_sources.push(row.provenance.source_key);
            let previous = d.revision;
            d.revision = d.revision.checked_add(1).ok_or(RegistryError::TooLarge)?;
            changes.push(put(
                DocumentKind::CapabilityDestination,
                destination.into(),
                Some(previous),
                &d,
            )?);
        }
        apply(v, &changes)
    }
    pub fn import(
        v: &mut Vault,
        destination: &DestinationRecord,
        rows: Vec<CapabilityDescriptorV1>,
    ) -> Result<()> {
        let current = Self::destination(v, &destination.scope.destination_id)?;
        if current.revision != destination.revision || current.scope != destination.scope {
            return Err(RegistryError::Conflict);
        }
        let existing = Self::rows(v, &current.scope)?;
        if rows.is_empty() {
            return Err(RegistryError::Invalid);
        }
        if rows.len()
            + existing
                .iter()
                .filter(|r| r.provenance.method != SourceMethod::PersonalSkillMetadata)
                .count()
            > MAX_ENTRIES
        {
            return Err(RegistryError::TooLarge);
        }
        let mut ids = HashSet::new();
        let mut keys: HashSet<_> = existing
            .iter()
            .map(|d| d.provenance.source_key.clone())
            .collect();
        let mut changes = Vec::new();
        for row in rows {
            validate_descriptor(&row, &current.scope)?;
            if row.revision != 1
                || !ids.insert(row.id.clone())
                || !keys.insert(row.provenance.source_key.clone())
                || v.get_document(DocumentKind::CapabilityDescriptor, &row.id)
                    .map_err(|_| RegistryError::Storage)?
                    .is_some()
            {
                return Err(RegistryError::Duplicate);
            }
            changes.push(put(
                DocumentKind::CapabilityDescriptor,
                row.id.clone(),
                None,
                &row,
            )?);
        }
        apply(v, &changes)
    }
    pub fn sync_discovery(
        v: &mut Vault,
        destination: &DestinationRecord,
        scanned: Vec<CapabilityDescriptorV1>,
    ) -> Result<()> {
        Self::sync_source(v, destination, scanned, SourceMethod::ProjectSkillMetadata)
    }
    pub fn sync_personal(
        v: &mut Vault,
        destination: &DestinationRecord,
        scanned: Vec<CapabilityDescriptorV1>,
    ) -> Result<()> {
        Self::sync_source(v, destination, scanned, SourceMethod::PersonalSkillMetadata)
    }
    fn sync_source(
        v: &mut Vault,
        destination: &DestinationRecord,
        mut scanned: Vec<CapabilityDescriptorV1>,
        method: SourceMethod,
    ) -> Result<()> {
        let current = Self::destination(v, &destination.scope.destination_id)?;
        if current.revision != destination.revision
            || current.scope != destination.scope
            || !(if method == SourceMethod::PersonalSkillMetadata {
                current.personal_discovery_enabled
            } else {
                current.discovery_enabled
            })
        {
            return Err(RegistryError::Conflict);
        }
        scanned.retain(|row| {
            !current
                .excluded_sources
                .contains(&row.provenance.source_key)
        });
        let existing = Self::rows(v, &current.scope)?;
        let old: HashMap<_, _> = existing
            .iter()
            .filter(|d| d.provenance.method == method)
            .map(|d| (d.provenance.source_key.clone(), d))
            .collect();
        let retained = existing.iter().filter(|r| r.provenance.method != method);
        let personal = retained
            .clone()
            .filter(|r| r.provenance.method == SourceMethod::PersonalSkillMetadata)
            .count()
            + if method == SourceMethod::PersonalSkillMetadata {
                scanned.len()
            } else {
                0
            };
        let nonpersonal = retained
            .filter(|r| r.provenance.method != SourceMethod::PersonalSkillMetadata)
            .count()
            + if method != SourceMethod::PersonalSkillMetadata {
                scanned.len()
            } else {
                0
            };
        if personal > MAX_PERSONAL_ENTRIES || nonpersonal > MAX_ENTRIES {
            return Err(RegistryError::TooLarge);
        }
        let manual_keys: HashSet<_> = existing
            .iter()
            .filter(|d| d.provenance.method != method)
            .map(|d| d.provenance.source_key.as_str())
            .collect();
        let mut seen = HashSet::new();
        let mut changes = Vec::new();
        for row in &mut scanned {
            validate_descriptor(row, &current.scope)?;
            if row.provenance.method != method {
                return Err(RegistryError::UnsafeSource);
            }
            if manual_keys.contains(row.provenance.source_key.as_str())
                || !seen.insert(row.provenance.source_key.clone())
            {
                return Err(RegistryError::Duplicate);
            }
            if let Some(prior) = old.get(&row.provenance.source_key) {
                if row.provenance.metadata_sha256 == prior.provenance.metadata_sha256 {
                    continue;
                }
                row.id = prior.id.clone();
                row.revision = prior
                    .revision
                    .checked_add(1)
                    .ok_or(RegistryError::TooLarge)?;
                changes.push(put(
                    DocumentKind::CapabilityDescriptor,
                    row.id.clone(),
                    Some(prior.revision),
                    row,
                )?);
            } else {
                changes.push(put(
                    DocumentKind::CapabilityDescriptor,
                    row.id.clone(),
                    None,
                    row,
                )?);
            }
        }
        for (key, row) in old {
            if !seen.contains(&key) {
                changes.push(DocumentChange::Delete {
                    kind: DocumentKind::CapabilityDescriptor,
                    id: row.id.clone(),
                    expected_revision: u64::from(row.revision),
                });
            }
        }
        if !changes.is_empty() {
            apply(v, &changes)?;
        }
        Ok(())
    }
}
