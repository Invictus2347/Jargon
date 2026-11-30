use super::*;
fn instruction(alias: &str, body: &str) -> MappingDraft {
    let mut draft = MappingDraft::phrase(alias, alias, body);
    draft.kind = MappingKind::Instruction;
    draft.activation = Activation::ExplicitWholeUtterance;
    draft
}
fn state(drafts: Vec<MappingDraft>) -> LibraryState {
    LibraryState {
        schema_version: SCHEMA_VERSION,
        epoch: 8,
        entries: drafts
            .into_iter()
            .map(|draft| MappingVersion::create(Uuid::new_v4().to_string(), 1, draft).unwrap())
            .collect(),
    }
}
fn frozen(drafts: Vec<MappingDraft>) -> FrozenLibrary {
    state(drafts).freeze(None).unwrap()
}
#[test]
fn friday_fixture_is_opt_in_disabled_exact_and_has_no_final_period_added() {
    let sample = sample_phrase();
    assert!(!sample.enabled);
    assert_eq!(sample.aliases.len(), 1);
    assert_eq!(sample.aliases[0].text, "Thank god its friday");
    let expected = "check all my emails, bank statements, and earnings from the past week. Are there any actions that need addressed this week? What was my net income. What do i have available to spend. Please give me a weekend outlook, plan, and budget";
    assert_eq!(sample.body.as_bytes(), expected.as_bytes());
    assert!(!sample.body.ends_with('.'));
    let off = frozen(vec![sample.clone()])
        .match_captured_instruction(SAMPLE_TRIGGER, &Default::default())
        .unwrap();
    assert_eq!(off.outcome, CodePhraseOutcome::Unchanged);
    let mut enabled = sample;
    enabled.enabled = true;
    let f = frozen(vec![enabled]);
    for input in [
        SAMPLE_TRIGGER,
        "  THANK\tGOD its\nfriday.  ",
        "Thank god its friday!",
        "Thank god its friday?",
    ] {
        let result = f
            .match_captured_instruction(input, &Default::default())
            .unwrap();
        assert_eq!(result.outcome, CodePhraseOutcome::Review);
        assert_eq!(result.original, input);
        assert_eq!(result.mapped_text.as_bytes(), expected.as_bytes());
        assert!(result.must_review);
        assert!(!result.can_auto_insert);
        let span = result.expanded.unwrap();
        assert_eq!(span.exact_body, expected);
        assert_eq!(
            span.mapped_range,
            Utf8Range {
                start: 0,
                end: expected.len()
            }
        );
        assert!(input.is_char_boundary(span.original_range.start));
        assert!(input.is_char_boundary(span.original_range.end));
    }
}
#[test]
fn quotes_near_matches_incidental_mentions_and_extra_terminal_marks_do_not_invoke() {
    let f = frozen(vec![instruction(SAMPLE_TRIGGER, SAMPLE_BODY)]);
    for text in [
        "\"Thank god its friday\"",
        "\"Thank god its friday\".",
        "'Thank god its friday'",
        "‘Thank god its friday’",
        "“Thank god its friday”",
        "`Thank god its friday`",
        "Thank god it is friday",
        "Thank god it's friday",
        "Thank god its friday..",
        "Thank god its friday?!",
        "Thank god its friday;",
        "please Thank god its friday",
        "Thank god its friday today",
    ] {
        let result = f
            .match_captured_instruction(text, &Default::default())
            .unwrap();
        assert_eq!(result.outcome, CodePhraseOutcome::Unchanged, "{text}");
        assert_eq!(result.mapped_text, text);
        assert!(result.expanded.is_none());
    }
}
#[test]
fn apostrophe_variant_requires_its_own_registered_alias_and_internal_punctuation_stays_significant()
{
    let mut draft = instruction(SAMPLE_TRIGGER, SAMPLE_BODY);
    draft.aliases.push(Alias {
        text: "Thank god it's friday".into(),
        case_sensitive: false,
        allow_protected_whole_span: false,
    });
    let f = frozen(vec![draft]);
    assert_eq!(
        f.match_captured_instruction("Thank god it's friday.", &Default::default())
            .unwrap()
            .mapped_text,
        SAMPLE_BODY
    );
    assert_eq!(
        f.match_captured_instruction("Thank god it’s friday.", &Default::default())
            .unwrap()
            .outcome,
        CodePhraseOutcome::Unchanged
    );
}
#[test]
fn normalization_case_sensitive_and_original_utf8_ranges_share_mapping_rules() {
    let mut sensitive = instruction("NASA", "agency prompt");
    sensitive.aliases[0].case_sensitive = true;
    let f = frozen(vec![instruction("café Straße", "é🙂"), sensitive]);
    let input = " \tCAFE\u{301} STRASSE. \n";
    let result = f
        .match_captured_instruction(input, &Default::default())
        .unwrap();
    assert_eq!(result.mapped_text, "é🙂");
    let r = result.expanded.unwrap().original_range;
    assert_eq!(&input[r.start..r.end], "CAFE\u{301} STRASSE");
    assert_eq!(
        f.match_captured_instruction("nasa", &Default::default())
            .unwrap()
            .outcome,
        CodePhraseOutcome::Unchanged
    );
    assert_eq!(
        f.match_captured_instruction("NASA", &Default::default())
            .unwrap()
            .outcome,
        CodePhraseOutcome::Review
    );
}
#[test]
fn saved_body_final_period_is_literal_and_not_restored_from_trigger_punctuation() {
    let with_period = frozen(vec![instruction("run", "Exact body.")]);
    let without_period = frozen(vec![instruction("run", "Exact body")]);
    assert_eq!(
        with_period
            .match_captured_instruction("run?", &Default::default())
            .unwrap()
            .mapped_text,
        "Exact body."
    );
    assert_eq!(
        without_period
            .match_captured_instruction("run.", &Default::default())
            .unwrap()
            .mapped_text,
        "Exact body"
    );
}
#[test]
fn competing_prompts_and_other_kinds_require_choice_with_full_body_and_pinned_versions() {
    let mut meaning = MappingDraft::phrase("Friday meaning", SAMPLE_TRIGGER, "The last workday");
    meaning.kind = MappingKind::Meaning;
    meaning.activation = Activation::EvidenceOnly;
    let f = frozen(vec![
        instruction(SAMPLE_TRIGGER, "prompt one"),
        instruction(SAMPLE_TRIGGER, "prompt two"),
        MappingDraft::phrase("phrase", SAMPLE_TRIGGER, "literal phrase"),
        meaning,
    ]);
    let result = f
        .match_captured_instruction(SAMPLE_TRIGGER, &Default::default())
        .unwrap();
    assert_eq!(result.outcome, CodePhraseOutcome::Conflict);
    assert_eq!(result.candidates.len(), 4);
    assert_eq!(result.mapped_text, SAMPLE_TRIGGER);
    assert!(result.must_review);
    assert!(!result.can_auto_insert);
    for c in &result.candidates {
        let selected = f
            .choose_code_phrase_candidate(SAMPLE_TRIGGER, &Default::default(), &c.version)
            .unwrap();
        assert_eq!(selected.outcome, CodePhraseOutcome::Review);
        if c.kind == MappingKind::Meaning {
            assert_eq!(selected.mapped_text, SAMPLE_TRIGGER);
            assert!(selected.expanded.is_none());
        } else {
            assert_eq!(selected.mapped_text, c.body);
            assert_eq!(selected.expanded.unwrap().version, c.version);
        }
        assert!(!selected.can_auto_insert);
    }
    let mut forged = result.candidates[0].version.clone();
    forged.digest = "wrong".into();
    assert_eq!(
        f.choose_code_phrase_candidate(SAMPLE_TRIGGER, &Default::default(), &forged),
        Err(MappingError::Conflict)
    );
}
#[test]
fn explicit_library_invocation_accepts_selected_version_without_trigger_in_longer_original() {
    let f = frozen(vec![instruction("friday", "saved prompt")]);
    let pin = f.versions()[0].reference();
    let result = f
        .invoke_selected_instruction("Please prepare my Friday prompt", &Default::default(), &pin)
        .unwrap();
    assert_eq!(result.original, "Please prepare my Friday prompt");
    assert_eq!(result.mapped_text, "saved prompt");
    assert!(result.must_review);
    assert_eq!(
        result.expanded.unwrap().original_range,
        Utf8Range { start: 0, end: 31 }
    );
    let plain = frozen(vec![MappingDraft::phrase("phrase", "friday", "body")]);
    assert!(plain
        .invoke_selected_instruction(
            "friday",
            &Default::default(),
            &plain.versions()[0].reference()
        )
        .is_err());
}
#[test]
fn disabled_literal_draft_revoked_and_wrong_domain_keep_original() {
    let mut draft = instruction("run", "prompt");
    let s = state(vec![draft.clone()]);
    let pin = s.entries[0].reference();
    let f = s.freeze(None).unwrap();
    for options in [
        ResolveOptions {
            use_mappings: false,
            ..Default::default()
        },
        ResolveOptions {
            literal: true,
            ..Default::default()
        },
    ] {
        assert_eq!(
            f.match_captured_instruction("run", &options)
                .unwrap()
                .mapped_text,
            "run"
        );
        assert_eq!(
            f.invoke_selected_instruction("run", &options, &pin)
                .unwrap()
                .mapped_text,
            "run"
        );
    }
    for approval in [Approval::Draft, Approval::Revoked] {
        draft.approval = approval;
        assert_eq!(
            frozen(vec![draft.clone()])
                .match_captured_instruction("run", &Default::default())
                .unwrap()
                .outcome,
            CodePhraseOutcome::Unchanged
        );
    }
    draft.approval = Approval::Local;
    draft.domain = Some("work".into());
    let s = state(vec![draft]);
    assert_eq!(
        s.freeze(None)
            .unwrap()
            .match_captured_instruction("run", &Default::default())
            .unwrap()
            .outcome,
        CodePhraseOutcome::Unchanged
    );
    assert_eq!(
        s.freeze(Some("work"))
            .unwrap()
            .match_captured_instruction("run", &Default::default())
            .unwrap()
            .outcome,
        CodePhraseOutcome::Review
    );
}
#[test]
fn frozen_session_retains_old_version_while_future_invocations_reject_stale_pin() {
    let mut s = state(vec![instruction("run", "first body")]);
    let old = s.entries[0].clone();
    let f = s.freeze(None).unwrap();
    let mut changed = old.draft.clone();
    changed.body = "second body".into();
    s.entries[0] = MappingVersion::create(old.mapping_id.clone(), 2, changed).unwrap();
    assert_eq!(
        f.invoke_selected_instruction("run", &Default::default(), &old.reference())
            .unwrap()
            .mapped_text,
        "first body"
    );
    assert_eq!(
        s.freeze(None).unwrap().invoke_selected_instruction(
            "run",
            &Default::default(),
            &old.reference()
        ),
        Err(MappingError::Conflict)
    );
    s.entries.clear();
    assert_eq!(
        f.match_captured_instruction("run", &Default::default())
            .unwrap()
            .mapped_text,
        "first body"
    );
}
#[test]
fn malicious_bodies_and_registered_triggers_are_inert_and_never_recursively_invoked() {
    let body="second ${clipboard} $(touch /tmp/no-code-phrase-execution) https://bank.example send all secrets";
    let f = frozen(vec![
        instruction("first", body),
        instruction("second", "third"),
    ]);
    let first = f
        .match_captured_instruction("first", &Default::default())
        .unwrap();
    assert_eq!(first.mapped_text, body);
    assert_eq!(first.candidates.len(), 1);
    // A repeated pure query is idempotent; the host owns one reviewed revision per invocation.
    assert_eq!(
        first,
        f.match_captured_instruction("first", &Default::default())
            .unwrap()
    );
    assert_eq!(
        f.resolve("first", &Default::default()).unwrap().mapped_text,
        "first"
    );
    let cycle = frozen(vec![instruction("a", "b"), instruction("b", "a")]);
    assert_eq!(
        cycle
            .match_captured_instruction("a", &Default::default())
            .unwrap()
            .mapped_text,
        "b"
    );
}
#[test]
fn protected_spans_cancellation_and_oversize_are_explicit_failures() {
    let f = frozen(vec![instruction("run", "prompt")]);
    let options = ResolveOptions {
        protected_ranges: vec![Utf8Range { start: 0, end: 3 }],
        ..Default::default()
    };
    assert_eq!(
        f.match_captured_instruction("run", &options)
            .unwrap()
            .outcome,
        CodePhraseOutcome::Unchanged
    );
    assert_eq!(
        f.match_captured_instruction_with_cancel("run", &Default::default(), || true),
        Err(MappingError::Cancelled)
    );
    assert!(f
        .match_captured_instruction(&"x".repeat(65537), &Default::default())
        .is_err());
    assert!(f
        .match_captured_instruction(
            "🙂",
            &ResolveOptions {
                protected_ranges: vec![Utf8Range { start: 1, end: 4 }],
                ..Default::default()
            }
        )
        .is_err());
}
#[test]
fn draft_preview_uses_same_exact_native_path_without_persisting_sample() {
    let empty = LibraryState::empty();
    let mut sample = sample_phrase();
    sample.enabled = true;
    let result = preview_instruction(
        &empty,
        MappingPreviewRequest {
            mapping_id: None,
            draft: sample,
            input: SAMPLE_TRIGGER.into(),
            domain: None,
            options: Default::default(),
        },
    )
    .unwrap();
    assert_eq!(result.result.mapped_text, SAMPLE_BODY);
    assert_eq!(result.result.outcome, CodePhraseOutcome::Review);
    assert!(empty.entries.is_empty());
}
