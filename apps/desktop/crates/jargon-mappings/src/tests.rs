use super::*;
fn version(draft: MappingDraft) -> MappingVersion {
    MappingVersion::create(Uuid::new_v4().to_string(), 1, draft).unwrap()
}
fn library(drafts: Vec<MappingDraft>) -> LibraryState {
    LibraryState {
        schema_version: 1,
        epoch: 7,
        entries: drafts.into_iter().map(version).collect(),
    }
}
fn run(drafts: Vec<MappingDraft>, text: &str) -> ResolveResult {
    library(drafts)
        .freeze(None)
        .unwrap()
        .resolve(text, &ResolveOptions::default())
        .unwrap()
}
fn phrase(alias: &str, body: &str) -> MappingDraft {
    MappingDraft::phrase(alias, alias, body)
}
#[test]
fn pinned_unicode_tables_and_full_fold_expansion_preserve_original_utf8() {
    assert_eq!(unicode_normalization::UNICODE_VERSION, (17, 0, 0));
    assert_eq!(caseless::UNICODE_VERSION, (16, 0, 0));
    assert_eq!(unicode_segmentation::UNICODE_VERSION, (17, 0, 0));
    let text = "🙂 Cafe\u{301} STRASSE, straße";
    let result = run(
        vec![phrase("café", "coffee"), phrase("Straße", "street")],
        text,
    );
    assert_eq!(result.original, text);
    assert_eq!(result.mapped_text, "🙂 coffee street, street");
    for applied in &result.applied {
        assert!(text.is_char_boundary(applied.original_range.start));
        assert!(text.is_char_boundary(applied.original_range.end));
        assert_eq!(
            &result.mapped_text[applied.mapped_range.start..applied.mapped_range.end],
            applied.exact_body
        );
    }
    assert_eq!(
        &text[result.applied[0].original_range.start..result.applied[0].original_range.end],
        "Cafe\u{301}"
    );
    assert_eq!(run(vec![phrase("s", "X")], "ß").mapped_text, "ß");
}
#[test]
fn matching_whitespace_only_changes_matched_original_span() {
    let r = run(
        vec![phrase("bower hall", "Bower Hall")],
        "  BOWER\t\n hall  party",
    );
    assert_eq!(r.mapped_text, "  Bower Hall  party");
    assert_eq!(r.applied[0].original_range, Utf8Range { start: 2, end: 14 });
}
#[test]
fn longest_leftmost_nonoverlapping_once_only_and_literal_body() {
    let r = run(
        vec![
            phrase("a", "b"),
            phrase("b", "c"),
            phrase("a b", "$1\\path.*${clipboard}"),
        ],
        "a b a bbb b",
    );
    assert_eq!(r.mapped_text, "$1\\path.*${clipboard} b bbb c");
    assert_eq!(
        run(vec![phrase("a", "b"), phrase("b", "c")], "a").mapped_text,
        "b"
    );
    let r = run(
        vec![phrase("x a", "first"), phrase("a a", "second")],
        "x a a a",
    );
    assert_eq!(r.mapped_text, "first second");
}
#[test]
fn exact_tokens_punctuation_apostrophes_and_case_sensitive_aliases() {
    let mut c = phrase("API", "interface");
    c.aliases[0].case_sensitive = true;
    assert_eq!(
        run(
            vec![c, phrase("C++", "C plus plus"), phrase("its", "IT IS")],
            "api API APIs C++ C++foo its it's it’s"
        )
        .mapped_text,
        "api interface APIs C plus plus C++foo IT IS it's it’s"
    );
}
#[test]
fn url_email_code_and_explicit_literals_are_protected_unless_whole_authored_trigger() {
    let frozen = library(vec![phrase("hall", "room")]).freeze(None).unwrap();
    let s = "hall https://hall.example hall@example.com `hall` ```hall``` hall";
    let options = ResolveOptions {
        protected_ranges: vec![Utf8Range {
            start: s.len() - 4,
            end: s.len(),
        }],
        ..Default::default()
    };
    assert_eq!(
        frozen.resolve(s, &options).unwrap().mapped_text,
        "room https://hall.example hall@example.com `hall` ```hall``` hall"
    );
    let mut whole = phrase("https://hall.example", "the site");
    whole.aliases[0].allow_protected_whole_span = true;
    assert_eq!(
        run(vec![whole], "https://hall.example").mapped_text,
        "the site"
    );
    assert_eq!(
        run(vec![phrase("hall", "room")], "`hall").mapped_text,
        "`hall"
    );
}
#[test]
fn conflict_stays_unchanged_and_blocks_auto_insert_but_other_spans_preview() {
    let r = run(
        vec![phrase("one", "1"), phrase("one", "ONE"), phrase("two", "2")],
        "one two",
    );
    assert_eq!(r.mapped_text, "one 2");
    assert_eq!(r.conflicts.len(), 1);
    assert!(!r.can_auto_insert);
    assert_eq!(r.conflicts[0].candidates.len(), 2);
}
#[test]
fn explicit_domain_only_overrides_generic_same_span() {
    let mut specialized = phrase("port", "network socket");
    specialized.domain = Some("software".into());
    let state = library(vec![phrase("port", "harbor"), specialized]);
    assert_eq!(
        state
            .freeze(None)
            .unwrap()
            .resolve("port", &Default::default())
            .unwrap()
            .mapped_text,
        "harbor"
    );
    assert_eq!(
        state
            .freeze(Some("software"))
            .unwrap()
            .resolve("port", &Default::default())
            .unwrap()
            .mapped_text,
        "network socket"
    );
    assert_eq!(
        state
            .freeze(Some("medicine"))
            .unwrap()
            .resolve("port", &Default::default())
            .unwrap()
            .mapped_text,
        "harbor"
    );
}
#[test]
fn meaning_is_evidence_only_and_instructions_never_activate_implicitly() {
    let mut meaning = phrase("cold", "Respiratory symptoms, depending on context");
    meaning.kind = MappingKind::Meaning;
    meaning.activation = Activation::EvidenceOnly;
    let mut instruction = phrase("friday", "secret prompt body");
    instruction.kind = MappingKind::Instruction;
    instruction.activation = Activation::ExplicitWholeUtterance;
    let r = run(
        vec![meaning, instruction],
        "cold friday \"friday\" mention friday",
    );
    assert_eq!(r.mapped_text, r.original);
    assert_eq!(r.meaning_evidence.len(), 1);
    assert!(r.applied.is_empty());
}
#[test]
fn literal_and_use_mappings_independently_suppress_transformations_and_evidence() {
    let frozen = library(vec![phrase("a", "b")]).freeze(None).unwrap();
    for (use_mappings, literal, expected) in [
        (true, false, "b"),
        (false, false, "a"),
        (true, true, "a"),
        (false, true, "a"),
    ] {
        let r = frozen
            .resolve(
                "a",
                &ResolveOptions {
                    use_mappings,
                    literal,
                    protected_ranges: vec![],
                },
            )
            .unwrap();
        assert_eq!(r.mapped_text, expected);
    }
}
#[test]
fn disabled_draft_revoked_and_unvalidated_locales_are_ineligible() {
    for (enabled, approval, locale) in [
        (false, Approval::Local, "en"),
        (true, Approval::Draft, "en"),
        (true, Approval::Revoked, "en"),
        (true, Approval::Local, "zh"),
    ] {
        let mut draft = phrase("a", "b");
        draft.enabled = enabled;
        draft.approval = approval;
        draft.locale = locale.into();
        assert_eq!(run(vec![draft], "a").mapped_text, "a");
    }
}
#[test]
fn authoring_rejects_duplicates_limits_invalid_activations_and_warns_hazards() {
    let mut p = phrase("straße", "x");
    p.aliases.push(Alias {
        text: "STRASSE".into(),
        case_sensitive: false,
        allow_protected_whole_span: false,
    });
    assert!(p.validate().is_err());
    for invalid in ["", " ", &"a".repeat(129)] {
        assert!(phrase(invalid, "x").validate().is_err());
    }
    assert!(phrase("a", &"x".repeat(8193)).validate().is_err());
    let mut p = phrase("a", "a");
    p.activation = Activation::ExplicitWholeUtterance;
    assert!(p.validate().is_err());
    p.activation = Activation::Inline;
    let w = authoring_warnings(&p, &LibraryState::empty());
    assert!(w.iter().any(|w| w.code == "common_word"));
    assert!(w.iter().any(|w| w.code == "cycle_or_chain"));
}
#[test]
fn invalid_offsets_cancellation_and_oversize_fail_without_partial_output() {
    let f = library(vec![phrase("a", "b")]).freeze(None).unwrap();
    assert_eq!(
        f.resolve_with_cancel("a", &Default::default(), || true),
        Err(MappingError::Cancelled)
    );
    assert!(f
        .resolve(
            "🙂",
            &ResolveOptions {
                protected_ranges: vec![Utf8Range { start: 1, end: 4 }],
                ..Default::default()
            }
        )
        .is_err());
    assert!(f.resolve(&"a".repeat(65537), &Default::default()).is_err());
}
#[test]
fn frozen_snapshot_keeps_exact_version_after_edits_and_delete() {
    let mut state = library(vec![phrase("a", "original body")]);
    let frozen = state.freeze(None).unwrap();
    let reference = frozen.versions()[0].reference();
    state.entries[0] = version(phrase("a", "edited"));
    state.entries.clear();
    let r = frozen.resolve("a", &Default::default()).unwrap();
    assert_eq!(r.mapped_text, "original body");
    assert_eq!(r.applied[0].version, reference);
}
#[cfg(feature = "repository")]
mod persistence {
    use super::*;
    use jargon_vault::{KeyStore, Vault, VaultError, VaultKey, VaultResult};
    use std::{cell::RefCell, collections::HashMap};
    #[derive(Default)]
    struct Keys(RefCell<HashMap<String, VaultKey>>);
    impl KeyStore for Keys {
        fn load(&self, id: &str) -> VaultResult<Option<VaultKey>> {
            Ok(self.0.borrow().get(id).cloned())
        }
        fn insert(&self, id: &str, key: &VaultKey) -> VaultResult<()> {
            if self.0.borrow().contains_key(id) {
                return Err(VaultError::KeyAlreadyExists);
            }
            self.0.borrow_mut().insert(id.into(), key.clone());
            Ok(())
        }
    }
    fn write(epoch: u64, previous: Option<&MappingVersion>, draft: MappingDraft) -> MappingWrite {
        MappingWrite {
            expected_epoch: epoch,
            mapping_id: previous.map(|v| v.mapping_id.clone()),
            expected_revision: previous.map(|v| v.revision),
            draft,
        }
    }
    #[test]
    fn encrypted_crud_history_restore_reopen_and_frozen_deleted_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mappings.sqlcipher");
        let keys = Keys::default();
        let id = Uuid::new_v4().to_string();
        let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
        let marker = "private-mapping-marker-846724";
        let first =
            MappingRepository::save(&mut vault, write(0, None, phrase("vault", marker))).unwrap();
        let frozen = MappingRepository::load(&vault)
            .unwrap()
            .freeze(None)
            .unwrap();
        let mut edit = first.draft.clone();
        edit.body = "edited body".into();
        edit.enabled = false;
        let second = MappingRepository::save(&mut vault, write(1, Some(&first), edit)).unwrap();
        assert_eq!(second.revision, 2);
        assert_ne!(first.version_id, second.version_id);
        assert!(MappingRepository::load(&vault)
            .unwrap()
            .freeze(None)
            .unwrap()
            .versions()
            .is_empty());
        let third = MappingRepository::restore(
            &mut vault,
            RestoreMapping {
                expected_epoch: 2,
                mapping_id: first.mapping_id.clone(),
                expected_revision: 2,
                version_id: first.version_id.clone(),
            },
        )
        .unwrap();
        assert_eq!(third.revision, 3);
        assert_eq!(third.draft, first.draft);
        assert_ne!(third.version_id, first.version_id);
        assert_eq!(
            MappingRepository::history(&vault, &first.mapping_id).unwrap(),
            vec![first.clone(), second, third.clone()]
        );
        MappingRepository::delete(
            &mut vault,
            DeleteMapping {
                expected_epoch: 3,
                mapping_id: first.mapping_id.clone(),
                expected_revision: 3,
            },
        )
        .unwrap();
        assert!(MappingRepository::load(&vault).unwrap().entries.is_empty());
        assert_eq!(
            frozen
                .resolve("vault", &Default::default())
                .unwrap()
                .mapped_text,
            marker
        );
        drop(vault);
        let bytes = std::fs::read(&path).unwrap();
        assert!(!bytes.starts_with(b"SQLite format 3"));
        assert!(!bytes.windows(marker.len()).any(|w| w == marker.as_bytes()));
        let vault = Vault::open(&path, &id, &keys).unwrap();
        assert_eq!(MappingRepository::load(&vault).unwrap().epoch, 4);
        assert_eq!(
            MappingRepository::history(&vault, &first.mapping_id)
                .unwrap()
                .len(),
            3
        );
    }
    #[test]
    fn collisions_and_stale_writers_are_atomic_and_domain_distinct_is_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let keys = Keys::default();
        let mut v =
            Vault::create_new(&dir.path().join("v"), &Uuid::new_v4().to_string(), &keys).unwrap();
        let first =
            MappingRepository::save(&mut v, write(0, None, phrase("Straße", "street"))).unwrap();
        assert!(matches!(
            MappingRepository::save(&mut v, write(1, None, phrase("STRASSE", "road"))),
            Err(MappingError::Collision(_))
        ));
        assert_eq!(MappingRepository::load(&v).unwrap().epoch, 1);
        assert_eq!(
            MappingRepository::save(&mut v, write(0, None, phrase("new", "body"))),
            Err(MappingError::Conflict)
        );
        let mut scoped = phrase("STRASSE", "street address");
        scoped.domain = Some("address".into());
        MappingRepository::save(&mut v, write(1, None, scoped)).unwrap();
        assert_eq!(
            MappingRepository::save(&mut v, write(1, Some(&first), phrase("Straße", "oops"))),
            Err(MappingError::Conflict)
        );
        assert_eq!(
            MappingRepository::history(&v, &first.mapping_id).unwrap(),
            vec![first]
        );
    }
}

#[test]
fn preview_uses_identical_resolver_and_reports_colliding_draft_without_saving() {
    let state = library(vec![phrase("bower hall", "Bower Hall")]);
    let expected = state
        .freeze(None)
        .unwrap()
        .resolve("bower hall", &Default::default())
        .unwrap();
    let response = preview(
        &state,
        MappingPreviewRequest {
            mapping_id: Some(state.entries[0].mapping_id.clone()),
            draft: state.entries[0].draft.clone(),
            input: "bower hall".into(),
            domain: None,
            options: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(response.result.mapped_text, expected.mapped_text);
    assert_eq!(response.result.original, expected.original);
    assert_eq!(
        response.result.applied[0].original_range,
        expected.applied[0].original_range
    );
    let conflict = preview(
        &state,
        MappingPreviewRequest {
            mapping_id: None,
            draft: phrase("BOWER HALL", "other"),
            input: "bower hall".into(),
            domain: None,
            options: Default::default(),
        },
    )
    .unwrap();
    assert!(!conflict.result.can_auto_insert);
    assert_eq!(state.entries.len(), 1);
}
#[test]
fn cancellation_between_aliases_discards_work_and_library_bounds_are_enforced() {
    let f = library(vec![phrase("a", "b"), phrase("c", "d")])
        .freeze(None)
        .unwrap();
    let calls = std::cell::Cell::new(0);
    let result = f.resolve_with_cancel("a c", &Default::default(), || {
        calls.set(calls.get() + 1);
        calls.get() > 2
    });
    assert_eq!(result, Err(MappingError::Cancelled));
    let mut state = library(
        (0..2001)
            .map(|i| phrase(&format!("alias{i}"), "body"))
            .collect(),
    );
    assert!(matches!(state.freeze(None), Err(MappingError::Limit(_))));
    state.entries.truncate(1);
    state.entries[0].draft.body = "tampered".into();
    assert_eq!(state.freeze(None), Err(MappingError::Corrupt));
}

#[test]
fn aggregate_result_budget_counts_repeated_meanings_bodies_conflicts_and_json_escaping() {
    let mut meaning = phrase("term", &"m".repeat(8192));
    meaning.kind = MappingKind::Meaning;
    meaning.activation = Activation::EvidenceOnly;
    let frozen = library(vec![meaning]).freeze(None).unwrap();
    assert!(matches!(
        frozen.resolve(&"term ".repeat(2200), &Default::default()),
        Err(MappingError::Limit(_))
    ));
    let small = frozen
        .resolve(&"term ".repeat(10), &Default::default())
        .unwrap();
    assert_eq!(small.meaning_evidence.len(), 10);
    assert!(serde_json::to_vec(&small).unwrap().len() < MAX_BUNDLE_BYTES);

    // Exact bodies are present both in mapped_text and in the protected provenance ledger.
    let frozen = library(vec![phrase("term", &"p".repeat(8192))])
        .freeze(None)
        .unwrap();
    assert!(matches!(
        frozen.resolve(&"term ".repeat(1100), &Default::default()),
        Err(MappingError::Limit(_))
    ));
    // Count actual JSON escaping, not just in-memory UTF-8 bytes.
    let frozen = library(vec![phrase("term", &"\0".repeat(4096))])
        .freeze(None)
        .unwrap();
    assert!(matches!(
        frozen.resolve(&"term ".repeat(400), &Default::default()),
        Err(MappingError::Limit(_))
    ));
    // Many short conflicts can exhaust the budget through version references alone.
    let frozen = library(
        (0..60)
            .map(|i| phrase("term", &format!("candidate {i}")))
            .collect(),
    )
    .freeze(None)
    .unwrap();
    assert!(matches!(
        frozen.resolve(&"term ".repeat(1500), &Default::default()),
        Err(MappingError::Limit(_))
    ));
}
