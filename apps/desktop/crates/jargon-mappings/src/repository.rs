//! Immutable versions and CAS heads stored only inside the encrypted vault.
use crate::*;
use jargon_vault::{DocumentChange, DocumentKind, StoredDocument, Vault, VaultError};
use serde_json::Value;
const INDEX_ID: &str = "c938df02-857b-4c5c-91b4-4d51c5996fef";
const RECORD_SCHEMA: u32 = 1;
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "recordType", rename_all = "snake_case", deny_unknown_fields)]
enum Record {
    JargonMappingIndexV1,
    JargonMappingHeadV1 {
        mapping_id: String,
        current_version: Option<String>,
    },
    JargonMappingVersionV1 {
        version: Box<MappingVersion>,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MappingWrite {
    pub expected_epoch: u64,
    pub mapping_id: Option<String>,
    pub expected_revision: Option<u64>,
    pub draft: MappingDraft,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteMapping {
    pub expected_epoch: u64,
    pub mapping_id: String,
    pub expected_revision: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RestoreMapping {
    pub expected_epoch: u64,
    pub mapping_id: String,
    pub expected_revision: u64,
    pub version_id: String,
}
pub struct MappingRepository;
fn storage(error: VaultError) -> MappingError {
    if error == VaultError::Conflict {
        MappingError::Conflict
    } else {
        MappingError::Storage(error.to_string())
    }
}
fn decode(doc: &StoredDocument) -> MappingResult<Record> {
    if doc.schema_version != RECORD_SCHEMA {
        return Err(MappingError::Corrupt);
    }
    serde_json::from_value(doc.value.clone()).map_err(|_| MappingError::Corrupt)
}
fn value(record: Record) -> MappingResult<Value> {
    serde_json::to_value(record).map_err(|_| MappingError::Corrupt)
}
fn put(
    id: String,
    expected_revision: Option<u64>,
    record: Record,
) -> MappingResult<DocumentChange> {
    Ok(DocumentChange::Put {
        kind: DocumentKind::Mapping,
        id,
        expected_revision,
        schema_version: RECORD_SCHEMA,
        value: value(record)?,
    })
}
fn epoch(vault: &Vault) -> MappingResult<u64> {
    match vault
        .get_document(DocumentKind::Mapping, INDEX_ID)
        .map_err(storage)?
    {
        None => Ok(0),
        Some(doc) => match decode(&doc)? {
            Record::JargonMappingIndexV1 => Ok(doc.revision),
            _ => Err(MappingError::Corrupt),
        },
    }
}
fn index_change(expected_epoch: u64) -> MappingResult<DocumentChange> {
    put(
        INDEX_ID.into(),
        (expected_epoch != 0).then_some(expected_epoch),
        Record::JargonMappingIndexV1,
    )
}
fn all_documents(vault: &Vault) -> MappingResult<Vec<StoredDocument>> {
    let mut docs = vec![];
    loop {
        let page = vault
            .list_documents(DocumentKind::Mapping, 500, docs.len() as u32)
            .map_err(storage)?;
        let count = page.len();
        docs.extend(page);
        if count < 500 {
            break;
        }
        if docs.len() > 10_000 {
            return Err(MappingError::Limit(
                "Vault mapping record limit reached".into(),
            ));
        }
    }
    Ok(docs)
}
impl MappingRepository {
    pub fn load(vault: &Vault) -> MappingResult<LibraryState> {
        let start_epoch = epoch(vault)?;
        let docs = all_documents(vault)?;
        let mut versions = std::collections::HashMap::new();
        let mut heads = vec![];
        for doc in &docs {
            match decode(doc)? {
                Record::JargonMappingIndexV1 => {
                    if doc.id != INDEX_ID {
                        return Err(MappingError::Corrupt);
                    }
                }
                Record::JargonMappingHeadV1 {
                    mapping_id,
                    current_version,
                } => {
                    if doc.id != mapping_id {
                        return Err(MappingError::Corrupt);
                    }
                    heads.push((mapping_id, current_version, doc.revision));
                }
                Record::JargonMappingVersionV1 { version } => {
                    version.validate()?;
                    if doc.id != version.version_id || doc.revision != 1 {
                        return Err(MappingError::Corrupt);
                    }
                    versions.insert(version.version_id.clone(), *version);
                }
            }
        }
        if start_epoch == 0 && !docs.is_empty() {
            return Err(MappingError::Corrupt);
        }
        let mut entries = vec![];
        for (id, current, revision) in heads {
            if let Some(current) = current {
                let version = versions.remove(&current).ok_or(MappingError::Corrupt)?;
                if version.mapping_id != id || version.revision != revision {
                    return Err(MappingError::Corrupt);
                }
                entries.push(version);
            }
        }
        if epoch(vault)? != start_epoch {
            return Err(MappingError::Conflict);
        }
        entries.sort_by(|a, b| {
            a.draft
                .label
                .cmp(&b.draft.label)
                .then(a.mapping_id.cmp(&b.mapping_id))
        });
        let state = LibraryState {
            schema_version: SCHEMA_VERSION,
            epoch: start_epoch,
            entries,
        };
        state.freeze(None)?; // bounds and integrity; does not change the library.
        Ok(state)
    }
    pub fn save(vault: &mut Vault, write: MappingWrite) -> MappingResult<MappingVersion> {
        write.draft.validate()?;
        let state = Self::load(vault)?;
        if state.epoch != write.expected_epoch {
            return Err(MappingError::Conflict);
        }
        let (mapping_id, revision) = match (&write.mapping_id, write.expected_revision) {
            (None, None) => (Uuid::new_v4().to_string(), 1),
            (Some(id), Some(expected)) if expected > 0 => {
                let doc = vault
                    .get_document(DocumentKind::Mapping, id)
                    .map_err(storage)?
                    .ok_or(MappingError::Conflict)?;
                if doc.revision != expected
                    || !matches!(decode(&doc)?, Record::JargonMappingHeadV1 { mapping_id, .. } if mapping_id == *id)
                {
                    return Err(MappingError::Conflict);
                }
                (
                    id.clone(),
                    expected.checked_add(1).ok_or(MappingError::Corrupt)?,
                )
            }
            _ => {
                return Err(MappingError::Invalid(
                    "Editing requires both mapping ID and expected revision".into(),
                ))
            }
        };
        let collisions: Vec<String> = state
            .entries
            .iter()
            .filter(|v| {
                v.mapping_id != mapping_id
                    && v.draft.domain == write.draft.domain
                    && v.draft.enabled
                    && v.draft.approval == Approval::Local
                    && write.draft.enabled
                    && write.draft.approval == Approval::Local
                    && v.draft
                        .aliases
                        .iter()
                        .any(|a| write.draft.aliases.iter().any(|b| aliases_collide(a, b)))
            })
            .map(|v| v.mapping_id.clone())
            .collect();
        if !collisions.is_empty() {
            return Err(MappingError::Collision(collisions));
        }
        let mut version = MappingVersion::create(mapping_id.clone(), revision, write.draft)?;
        if let Some(previous) = state.entries.iter().find(|v| v.mapping_id == mapping_id) {
            version.imported_from = previous.imported_from.clone();
        }
        let mut next = state;
        next.entries.retain(|v| v.mapping_id != mapping_id);
        next.entries.push(version.clone());
        next.freeze(None)?;
        vault
            .apply_documents(&[
                index_change(write.expected_epoch)?,
                put(
                    version.version_id.clone(),
                    None,
                    Record::JargonMappingVersionV1 {
                        version: Box::new(version.clone()),
                    },
                )?,
                put(
                    mapping_id.clone(),
                    write.expected_revision,
                    Record::JargonMappingHeadV1 {
                        mapping_id,
                        current_version: Some(version.version_id.clone()),
                    },
                )?,
            ])
            .map_err(storage)?;
        Ok(version)
    }
    /// One epoch-CAS transaction for the entire selected import. Local identities
    /// are fresh; exact exported references remain explicit immutable provenance.
    pub fn import(
        vault: &mut Vault,
        expected_epoch: u64,
        drafts: Vec<ImportedDraft>,
    ) -> MappingResult<Vec<MappingVersion>> {
        let state = Self::load(vault)?;
        if state.epoch != expected_epoch {
            return Err(MappingError::Conflict);
        }
        if drafts.is_empty() || state.entries.len() + drafts.len() > MAX_ENTRIES {
            return Err(MappingError::Limit(
                "Import exceeds the 2,000 personal entry limit".into(),
            ));
        }
        let mut versions = Vec::with_capacity(drafts.len());
        let mut next = state.clone();
        for item in drafts {
            let mut version = MappingVersion::create(Uuid::new_v4().to_string(), 1, item.draft)?;
            version.imported_from = item.origin_versions;
            version.validate()?;
            versions.push(version.clone());
            next.entries.push(version);
        }
        next.freeze(None)?;
        // Validate the entire candidate set before opening the mutation batch.
        let mut aliases =
            std::collections::HashMap::<(Option<String>, String), Vec<(&Alias, &String)>>::new();
        let mut comparisons = 0usize;
        for version in &next.entries {
            if !version.draft.enabled || version.draft.approval != Approval::Local {
                continue;
            }
            for alias in &version.draft.aliases {
                let key = (
                    version.draft.domain.clone(),
                    crate::resolver::normalize_alias(&alias.text, false),
                );
                let entries = aliases.entry(key).or_default();
                for (other, id) in entries.iter() {
                    comparisons += 1;
                    if comparisons > 200_000 {
                        return Err(MappingError::Limit(
                            "Too many alias comparisons; split the import".into(),
                        ));
                    }
                    if *id != &version.mapping_id && aliases_collide(alias, other) {
                        return Err(MappingError::Collision(vec![
                            (*id).clone(),
                            version.mapping_id.clone(),
                        ]));
                    }
                }
                entries.push((alias, &version.mapping_id));
            }
        }
        let mut changes = vec![index_change(expected_epoch)?];
        for version in &versions {
            changes.push(put(
                version.version_id.clone(),
                None,
                Record::JargonMappingVersionV1 {
                    version: Box::new(version.clone()),
                },
            )?);
            changes.push(put(
                version.mapping_id.clone(),
                None,
                Record::JargonMappingHeadV1 {
                    mapping_id: version.mapping_id.clone(),
                    current_version: Some(version.version_id.clone()),
                },
            )?);
        }
        vault.apply_documents(&changes).map_err(storage)?;
        Ok(versions)
    }
    pub fn delete(vault: &mut Vault, request: DeleteMapping) -> MappingResult<()> {
        if epoch(vault)? != request.expected_epoch {
            return Err(MappingError::Conflict);
        }
        let doc = vault
            .get_document(DocumentKind::Mapping, &request.mapping_id)
            .map_err(storage)?
            .ok_or(MappingError::Conflict)?;
        if doc.revision != request.expected_revision
            || !matches!(
                decode(&doc)?,
                Record::JargonMappingHeadV1 {
                    current_version: Some(_),
                    ..
                }
            )
        {
            return Err(MappingError::Conflict);
        }
        // A tombstone retains revision monotonicity; frozen session clones and history remain intact.
        vault
            .apply_documents(&[
                index_change(request.expected_epoch)?,
                put(
                    request.mapping_id.clone(),
                    Some(request.expected_revision),
                    Record::JargonMappingHeadV1 {
                        mapping_id: request.mapping_id,
                        current_version: None,
                    },
                )?,
            ])
            .map_err(storage)
    }
    pub fn history(vault: &Vault, mapping_id: &str) -> MappingResult<Vec<MappingVersion>> {
        if Uuid::parse_str(mapping_id).is_err() {
            return Err(MappingError::Invalid("Invalid mapping ID".into()));
        }
        let start = epoch(vault)?;
        let mut versions = vec![];
        for doc in all_documents(vault)? {
            if let Record::JargonMappingVersionV1 { version } = decode(&doc)? {
                if version.mapping_id == mapping_id {
                    version.validate()?;
                    if doc.id != version.version_id || doc.revision != 1 {
                        return Err(MappingError::Corrupt);
                    }
                    versions.push(*version);
                }
            }
        }
        if epoch(vault)? != start {
            return Err(MappingError::Conflict);
        }
        versions.sort_by_key(|v| v.revision);
        Ok(versions)
    }
    pub fn restore(vault: &mut Vault, request: RestoreMapping) -> MappingResult<MappingVersion> {
        let doc = vault
            .get_document(DocumentKind::Mapping, &request.version_id)
            .map_err(storage)?
            .ok_or(MappingError::Invalid("Saved version is unavailable".into()))?;
        let Record::JargonMappingVersionV1 { version } = decode(&doc)? else {
            return Err(MappingError::Corrupt);
        };
        version.validate()?;
        if doc.revision != 1
            || doc.id != version.version_id
            || version.mapping_id != request.mapping_id
        {
            return Err(MappingError::Corrupt);
        }
        Self::save(
            vault,
            MappingWrite {
                expected_epoch: request.expected_epoch,
                mapping_id: Some(request.mapping_id),
                expected_revision: Some(request.expected_revision),
                draft: version.draft,
            },
        )
    }
}
