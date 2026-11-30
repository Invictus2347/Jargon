//! Portable, inert personal content. File access and expiring preview ownership
//! belong to the native host. This module never evaluates text or applies rows.
use crate::*;
use std::collections::HashSet;
pub const MAX_IMPORT_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_IMPORT_ROWS: usize = 5_000;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortableFormat {
    Json,
    Csv,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableLibrary {
    pub schema_version: u32,
    pub entries: Vec<MappingVersion>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRow {
    pub row: usize,
    pub draft: Option<MappingDraft>,
    pub origin_versions: Vec<VersionRef>,
    pub errors: Vec<String>,
    pub conflicts: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub base_epoch: u64,
    pub rows: Vec<ImportRow>,
    pub warnings: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportAction {
    Add,
    Disabled,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImportChoice {
    pub row: usize,
    pub action: ImportAction,
}
#[derive(Debug, Clone)]
pub struct ImportedDraft {
    pub draft: MappingDraft,
    pub origin_versions: Vec<VersionRef>,
}
fn invalid(message: &str) -> MappingError {
    MappingError::Invalid(message.into())
}
fn limit(message: &str) -> MappingError {
    MappingError::Limit(message.into())
}
/// RFC4180 records with strict quoting. Physical newlines inside quoted fields
/// are data; row limits count records, and all bytes are bounded before parsing.
fn csv_records(text: &str) -> MappingResult<Vec<Vec<String>>> {
    let mut records = vec![];
    let mut row = vec![];
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    let mut closed = false;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() && !closed => quoted = true,
            '"' => return Err(invalid("Unexpected quote in CSV field.")),
            ',' => {
                row.push(std::mem::take(&mut field));
                closed = false;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut row));
                closed = false;
                if records.len() > MAX_IMPORT_ROWS + 1 {
                    return Err(limit("CSV exceeds 5,000 data rows."));
                }
            }
            _ if closed => return Err(invalid("Unexpected text after closing CSV quote.")),
            _ => field.push(c),
        }
    }
    if quoted {
        return Err(invalid("Unterminated CSV quote."));
    }
    if !row.is_empty() || !field.is_empty() || closed {
        row.push(field);
        records.push(row);
    }
    if records.len() > MAX_IMPORT_ROWS + 1 {
        return Err(limit("CSV exceeds 5,000 data rows."));
    }
    Ok(records)
}
fn csv_draft(row: &[String]) -> MappingResult<MappingDraft> {
    if row.len() != 5 {
        return Err(invalid(
            "Expected five CSV columns: kind,label,alias,body,domain.",
        ));
    }
    let mut draft = MappingDraft::phrase(row[1].clone(), row[2].clone(), row[3].clone());
    match row[0].as_str() {
        "phrase" => {}
        "meaning" => {
            draft.kind = MappingKind::Meaning;
            draft.activation = Activation::EvidenceOnly;
        }
        "instruction" => {
            draft.kind = MappingKind::Instruction;
            draft.activation = Activation::ExplicitWholeUtterance;
        }
        _ => return Err(invalid("Unknown mapping kind.")),
    }
    draft.domain = (!row[4].is_empty()).then(|| row[4].clone());
    draft.source = "Explicit CSV import".into();
    draft.validate()?;
    Ok(draft)
}
pub fn preview_import(
    library: &LibraryState,
    bytes: &[u8],
    format: PortableFormat,
) -> MappingResult<ImportPreview> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(limit("Import exceeds 5 MiB."));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| invalid("Import must be UTF-8."))?
        .trim_start_matches('\u{feff}');
    library.freeze(None)?;
    let mut warnings = vec![];
    // Account for escaped JSON before appending each row and repeated conflict
    // label. File size alone does not bound an amplified preview response.
    let mut budget = crate::resolver::ResultBudget { used: 1024 };
    let mut rows = match format {
        PortableFormat::Json => json_rows(text, &mut budget)?,
        PortableFormat::Csv => {
            let rows = csv_rows(text, &mut budget)?;
            warnings.push("CSV has one alias per row and cannot retain case sensitivity, examples, version references or full provenance. Spreadsheet-safe apostrophes are retained literally; review them before enabling entries. Use JSON for a lossless library transfer.".into());
            rows
        }
    };
    if rows.is_empty() {
        return Err(invalid("The file contains no entries."));
    }
    mark_conflicts(library, &mut rows, &mut budget)?;
    warnings.push("Collision previews show up to 10 matches per row. Apply rechecks the complete selected set.".into());
    // Collisions can be resolved by skipping a row or adding it disabled. The
    // batch repository checks the actual selected set atomically again.
    Ok(ImportPreview {
        base_epoch: library.epoch,
        rows,
        warnings,
    })
}
/// Rows of a versioned Jargon JSON library file; each entry is checked on its own.
fn json_rows(
    text: &str,
    budget: &mut crate::resolver::ResultBudget,
) -> MappingResult<Vec<ImportRow>> {
    let mut rows = vec![];
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Envelope {
        schema_version: u32,
        entries: Vec<serde_json::Value>,
    }
    let bundle: Envelope =
        serde_json::from_str(text).map_err(|_| invalid("Invalid versioned Jargon JSON file."))?;
    if bundle.schema_version != 1 {
        return Err(invalid("Unsupported library file version."));
    }
    if bundle.entries.len() > MAX_IMPORT_ROWS {
        return Err(limit("Import exceeds 5,000 rows."));
    }
    for (i, value) in bundle.entries.into_iter().enumerate() {
        let parsed = serde_json::from_value::<MappingVersion>(value)
            .map_err(|_| invalid("Invalid entry schema."))
            .and_then(|v| {
                v.validate()?;
                Ok(v)
            });
        let mut row = ImportRow {
            row: i + 1,
            draft: None,
            origin_versions: vec![],
            errors: vec![],
            conflicts: vec![],
        };
        match parsed {
            Ok(v) => {
                row.origin_versions = v.imported_from.clone();
                if !row.origin_versions.contains(&v.reference()) {
                    row.origin_versions.push(v.reference());
                }
                if row.origin_versions.len() > 16 {
                    row.errors
                        .push("Import lineage exceeds 16 references.".into());
                }
                row.draft = Some(v.draft);
            }
            Err(e) => row.errors.push(e.to_string()),
        }
        budget.reserve(&row, 1)?;
        rows.push(row);
    }
    Ok(rows)
}
/// Rows of a `kind,label,alias,body,domain` CSV file.
fn csv_rows(
    text: &str,
    budget: &mut crate::resolver::ResultBudget,
) -> MappingResult<Vec<ImportRow>> {
    let mut rows = vec![];
    let records = csv_records(text)?;
    if records
        .first()
        .map(|r| r.iter().map(String::as_str).collect::<Vec<_>>())
        != Some(vec!["kind", "label", "alias", "body", "domain"])
    {
        return Err(invalid("CSV header must be kind,label,alias,body,domain."));
    }
    for (i, values) in records.into_iter().skip(1).enumerate() {
        let parsed = csv_draft(&values);
        let row = ImportRow {
            row: i + 1,
            draft: parsed.as_ref().ok().cloned(),
            origin_versions: vec![],
            errors: parsed
                .err()
                .map(|e| vec![e.to_string()])
                .unwrap_or_default(),
            conflicts: vec![],
        };
        budget.reserve(&row, 1)?;
        rows.push(row);
    }
    Ok(rows)
}
/// Marks each enabled local row with up to 10 existing or imported entries whose aliases
/// collide with its own.
fn mark_conflicts(
    library: &LibraryState,
    rows: &mut [ImportRow],
    budget: &mut crate::resolver::ResultBudget,
) -> MappingResult<()> {
    // Bound collision previews as well as file bytes: a malicious file cannot
    // cause a quadratic unbounded normalization pass or a huge result payload.
    let mut index =
        std::collections::HashMap::<(Option<String>, String), Vec<(usize, Alias, String)>>::new();
    for (id, label, draft) in library
        .entries
        .iter()
        .enumerate()
        .map(|(i, v)| {
            (
                i + MAX_IMPORT_ROWS + 1,
                format!("Existing: {}", v.draft.label),
                &v.draft,
            )
        })
        .chain(rows.iter().filter_map(|r| {
            r.draft
                .as_ref()
                .map(|d| (r.row, format!("Import row {}", r.row), d))
        }))
    {
        if draft.enabled && draft.approval == Approval::Local {
            for alias in &draft.aliases {
                index
                    .entry((
                        draft.domain.clone(),
                        crate::resolver::normalize_alias(&alias.text, false),
                    ))
                    .or_default()
                    .push((id, alias.clone(), label.clone()));
            }
        }
    }
    let mut comparisons = 0usize;
    for row in rows.iter_mut() {
        if let Some(draft) = &row.draft {
            if !draft.enabled || draft.approval != Approval::Local {
                continue;
            }
            let mut matched = HashSet::new();
            'aliases: for alias in &draft.aliases {
                if let Some(candidates) = index.get(&(
                    draft.domain.clone(),
                    crate::resolver::normalize_alias(&alias.text, false),
                )) {
                    for (id, other, label) in candidates {
                        comparisons += 1;
                        if comparisons > 200_000 {
                            return Err(limit(
                                "Too many alias comparisons. Split the import into smaller files.",
                            ));
                        }
                        if *id != row.row && aliases_collide(alias, other) && matched.insert(*id) {
                            budget.reserve(label, 1)?;
                            row.conflicts.push(label.clone());
                            if row.conflicts.len() == 10 {
                                break 'aliases;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
pub fn select_import(
    preview: &ImportPreview,
    choices: &[ImportChoice],
) -> MappingResult<Vec<ImportedDraft>> {
    if choices.is_empty() || choices.len() > MAX_ENTRIES {
        return Err(limit("Select 1–2,000 personal entries."));
    }
    let mut seen = HashSet::new();
    let mut selected = vec![];
    for choice in choices {
        if !seen.insert(choice.row) {
            return Err(invalid("An import row was selected twice."));
        }
        let row = preview
            .rows
            .iter()
            .find(|r| r.row == choice.row)
            .ok_or_else(|| invalid("Unknown import row."))?;
        if !row.errors.is_empty() {
            return Err(invalid("Fix or skip invalid import rows."));
        }
        let mut draft = row
            .draft
            .clone()
            .ok_or_else(|| invalid("Invalid import row."))?;
        if choice.action == ImportAction::Disabled {
            draft.enabled = false;
        }
        selected.push(ImportedDraft {
            draft,
            origin_versions: row.origin_versions.clone(),
        });
    }
    Ok(selected)
}
fn safe_csv(value: &str) -> String {
    let dangerous = value.starts_with(['\t', '\r', '\n'])
        || value.trim_start().starts_with(['=', '+', '-', '@']);
    let neutral = if dangerous {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    format!("\"{}\"", neutral.replace('"', "\"\""))
}
pub fn export_library(
    library: &LibraryState,
    selected: &[VersionRef],
    format: PortableFormat,
) -> MappingResult<Vec<u8>> {
    library.freeze(None)?;
    if selected.is_empty() || selected.len() > MAX_ENTRIES {
        return Err(limit("Select personal entries to export."));
    }
    let mut ids = HashSet::new();
    let mut entries = vec![];
    for reference in selected {
        if !ids.insert(&reference.version_id) {
            return Err(invalid("Duplicate export entry."));
        }
        entries.push(
            library
                .entries
                .iter()
                .find(|v| v.reference() == *reference)
                .ok_or(MappingError::Conflict)?
                .clone(),
        );
    }
    let bytes = match format {
        PortableFormat::Json => serde_json::to_vec_pretty(&PortableLibrary {
            schema_version: 1,
            entries,
        })
        .map_err(|_| MappingError::Corrupt)?,
        PortableFormat::Csv => {
            let mut text = String::from("kind,label,alias,body,domain\r\n");
            let mut row_count = 0;
            for version in entries {
                let d = version.draft;
                let kind = match d.kind {
                    MappingKind::Phrase => "phrase",
                    MappingKind::Meaning => "meaning",
                    MappingKind::Instruction => "instruction",
                };
                for alias in d.aliases {
                    row_count += 1;
                    if row_count > MAX_IMPORT_ROWS {
                        return Err(limit("CSV exceeds 5,000 rows. Select fewer entries."));
                    }
                    text.push_str(
                        &[
                            kind,
                            &d.label,
                            &alias.text,
                            &d.body,
                            d.domain.as_deref().unwrap_or(""),
                        ]
                        .into_iter()
                        .map(safe_csv)
                        .collect::<Vec<_>>()
                        .join(","),
                    );
                    text.push_str("\r\n");
                }
            }
            text.into_bytes()
        }
    };
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(limit(
            "Export exceeds the portable 5 MiB limit. Select fewer entries.",
        ));
    }
    Ok(bytes)
}
#[cfg(test)]
mod tests;
