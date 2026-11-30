use super::*;
fn library() -> LibraryState {
    let mut meaning = MappingDraft::phrase("Meaning", "layout", "Spatial arrangement");
    meaning.kind = MappingKind::Meaning;
    meaning.activation = Activation::EvidenceOnly;
    let mut phrase = MappingDraft::phrase("Name", "avery", "Avery Example");
    phrase.aliases.push(Alias {
        text: "AE".into(),
        case_sensitive: true,
        allow_protected_whole_span: false,
    });
    LibraryState {
        schema_version: 1,
        epoch: 9,
        entries: vec![phrase, meaning, sample_phrase()]
            .into_iter()
            .map(|d| MappingVersion::create(Uuid::new_v4().to_string(), 4, d).unwrap())
            .collect(),
    }
}
#[test]
fn json_roundtrips_every_kind_alias_examples_and_exact_version_refs() {
    let library = library();
    let refs: Vec<_> = library
        .entries
        .iter()
        .map(MappingVersion::reference)
        .collect();
    let bytes = export_library(&library, &refs, PortableFormat::Json).unwrap();
    let restored: PortableLibrary = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(restored.entries, library.entries);
    let preview = preview_import(&LibraryState::empty(), &bytes, PortableFormat::Json).unwrap();
    for (row, original) in preview.rows.iter().zip(&library.entries) {
        assert_eq!(row.draft.as_ref(), Some(&original.draft));
        assert_eq!(row.origin_versions, vec![original.reference()]);
        assert!(row.errors.is_empty());
    }
}
#[test]
fn rejects_unknown_schema_invalid_encoding_size_and_reports_invalid_row() {
    assert!(preview_import(
        &LibraryState::empty(),
        b"{\"schemaVersion\":2,\"entries\":[]}",
        PortableFormat::Json
    )
    .is_err());
    assert!(preview_import(&LibraryState::empty(), &[255], PortableFormat::Csv).is_err());
    assert!(preview_import(
        &LibraryState::empty(),
        &vec![b' '; MAX_IMPORT_BYTES + 1],
        PortableFormat::Csv
    )
    .is_err());
    let preview = preview_import(
        &LibraryState::empty(),
        b"{\"schemaVersion\":1,\"entries\":[{}]}",
        PortableFormat::Json,
    )
    .unwrap();
    assert!(!preview.rows[0].errors.is_empty());
    assert!(select_import(
        &preview,
        &[ImportChoice {
            row: 1,
            action: ImportAction::Add
        }]
    )
    .is_err());
}
#[test]
fn csv_handles_quotes_and_newlines_without_interpreting_formulas() {
    let text = "kind,label,alias,body,domain\r\nphrase,\"Quoted, name\",trigger,\"first\nsecond \"\"quote\"\"\",\r\n";
    let preview =
        preview_import(&LibraryState::empty(), text.as_bytes(), PortableFormat::Csv).unwrap();
    assert_eq!(
        preview.rows[0].draft.as_ref().unwrap().body,
        "first\nsecond \"quote\""
    );
    assert!(csv_records("\"unterminated").is_err());
    assert!(csv_records("\"closed\"extra,x").is_err());
    let mut lib = library();
    lib.entries[0] = MappingVersion::create(
        Uuid::new_v4().to_string(),
        1,
        MappingDraft::phrase("=SUM(1)", "@alias", "\t=HYPERLINK(\"danger\")"),
    )
    .unwrap();
    let bytes = export_library(&lib, &[lib.entries[0].reference()], PortableFormat::Csv).unwrap();
    let records = csv_records(std::str::from_utf8(&bytes).unwrap()).unwrap();
    assert!(records[1][1].starts_with("'="));
    assert!(records[1][2].starts_with("'@"));
    assert!(records[1][3].starts_with("'\t="));
}
#[test]
fn collisions_are_visible_and_rows_can_be_skipped_or_disabled() {
    let library = library();
    let bytes = export_library(
        &library,
        &[library.entries[0].reference()],
        PortableFormat::Json,
    )
    .unwrap();
    let preview = preview_import(&library, &bytes, PortableFormat::Json).unwrap();
    assert!(!preview.rows[0].conflicts.is_empty());
    let selected = select_import(
        &preview,
        &[ImportChoice {
            row: 1,
            action: ImportAction::Disabled,
        }],
    )
    .unwrap();
    assert!(!selected[0].draft.enabled);
    assert!(select_import(
        &preview,
        &[
            ImportChoice {
                row: 1,
                action: ImportAction::Add
            },
            ImportChoice {
                row: 1,
                action: ImportAction::Add
            }
        ]
    )
    .is_err());
}
#[test]
fn limits_csv_records_and_exact_export_selection() {
    let csv =
        "kind,label,alias,body,domain\n".to_owned() + &"phrase,label,key,body,\n".repeat(5001);
    assert!(preview_import(&LibraryState::empty(), csv.as_bytes(), PortableFormat::Csv).is_err());
    let lib = library();
    let mut stale = lib.entries[0].reference();
    stale.revision += 1;
    assert!(export_library(&lib, &[stale], PortableFormat::Json).is_err());
    assert!(export_library(&lib, &[], PortableFormat::Json).is_err());
}
#[cfg(feature = "repository")]
mod persistence {
    use super::*;
    use jargon_vault::{KeyStore, Vault, VaultKey, VaultResult};
    use std::{cell::RefCell, collections::HashMap};
    #[derive(Default)]
    struct Keys(RefCell<HashMap<String, VaultKey>>);
    impl KeyStore for Keys {
        fn load(&self, id: &str) -> VaultResult<Option<VaultKey>> {
            Ok(self.0.borrow().get(id).cloned())
        }
        fn insert(&self, id: &str, key: &VaultKey) -> VaultResult<()> {
            self.0.borrow_mut().insert(id.into(), key.clone());
            Ok(())
        }
    }
    fn new_vault(path: &std::path::Path) -> Vault {
        Vault::create_new(path, &Uuid::new_v4().to_string(), &Keys::default()).unwrap()
    }
    #[test]
    fn atomic_import_rejects_stale_collision_and_capacity_without_partial_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = new_vault(&dir.path().join("vault"));
        let drafts = (0..260)
            .map(|i| ImportedDraft {
                draft: MappingDraft::phrase(format!("row{i}"), format!("alias{i}"), "body"),
                origin_versions: vec![],
            })
            .collect();
        // More than the old 500-document batch cap, still one atomic epoch.
        let added = MappingRepository::import(&mut vault, 0, drafts).unwrap();
        assert_eq!(added.len(), 260);
        let before = MappingRepository::load(&vault).unwrap();
        assert_eq!(before.epoch, 1);
        let bad = || {
            vec![
                ImportedDraft {
                    draft: MappingDraft::phrase("new", "new", "body"),
                    origin_versions: vec![],
                },
                ImportedDraft {
                    draft: MappingDraft::phrase("collision", "alias1", "bad"),
                    origin_versions: vec![],
                },
            ]
        };
        assert!(MappingRepository::import(&mut vault, 1, bad()).is_err());
        assert_eq!(MappingRepository::load(&vault).unwrap(), before);
        assert!(MappingRepository::import(&mut vault, 0, bad()).is_err());
        assert_eq!(MappingRepository::load(&vault).unwrap(), before);
    }
    #[test]
    fn import_lineage_survives_local_edits_and_export() {
        let dir = tempfile::tempdir().unwrap();
        let mut vault = new_vault(&dir.path().join("vault"));
        let original = library().entries[0].clone();
        let added = MappingRepository::import(
            &mut vault,
            0,
            vec![ImportedDraft {
                draft: original.draft.clone(),
                origin_versions: vec![original.reference()],
            }],
        )
        .unwrap()
        .remove(0);
        let mut draft = added.draft.clone();
        draft.body = "Updated local name".into();
        let edited = MappingRepository::save(
            &mut vault,
            MappingWrite {
                expected_epoch: 1,
                mapping_id: Some(added.mapping_id),
                expected_revision: Some(1),
                draft,
            },
        )
        .unwrap();
        assert_eq!(edited.imported_from, vec![original.reference()]);
        let current = MappingRepository::load(&vault).unwrap();
        let bytes = export_library(&current, &[edited.reference()], PortableFormat::Json).unwrap();
        let parsed: PortableLibrary = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed.entries[0].imported_from, vec![original.reference()]);
    }
}

#[test]
fn amplified_conflict_preview_is_rejected_before_exceeding_result_budget() {
    let mut existing = LibraryState::empty();
    for index in 0..10 {
        let alias: String = "hello"
            .chars()
            .enumerate()
            .map(|(bit, c)| {
                if index & (1 << bit) != 0 {
                    c.to_ascii_uppercase()
                } else {
                    c
                }
            })
            .collect();
        let mut draft = MappingDraft::phrase("L".repeat(512), alias, "body");
        draft.aliases[0].case_sensitive = true;
        existing
            .entries
            .push(MappingVersion::create(Uuid::new_v4().to_string(), 1, draft).unwrap());
    }
    let csv =
        "kind,label,alias,body,domain\n".to_owned() + &"phrase,label,hello,body,\n".repeat(5000);
    assert!(csv.len() < MAX_IMPORT_BYTES);
    assert!(matches!(
        preview_import(&existing, csv.as_bytes(), PortableFormat::Csv),
        Err(MappingError::Limit(_))
    ));
}
