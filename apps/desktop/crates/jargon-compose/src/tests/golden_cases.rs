//! Byte-level pins on what every provider receives and what validation returns. Each case
//! digests the compiled policy, payload and both result schemas (or the bypass reason), so any
//! change to the wire, however small, shows up here as a changed digest.
use super::*;

/// FNV-1a: stable across toolchains, unlike `DefaultHasher`, and needs no dependency.
fn digest(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn describe(outcome: Result<Compilation>) -> String {
    match outcome {
        Ok(Compilation::Bypass { text, reason }) => {
            format!("bypass {reason} {}", digest(text.as_bytes()))
        }
        Ok(Compilation::Prepared(c)) => format!(
            "policy {} payload {} schema {} portable {}",
            digest(c.policy().as_bytes()),
            digest(c.payload().as_bytes()),
            digest(c.result_schema().as_bytes()),
            digest(c.portable_result_schema().as_bytes()),
        ),
        Err(error) => format!("error {error:?}"),
    }
}

fn compiled_v1(r: &ComposeRequestV1, budget: &dyn WireBudget) -> String {
    describe(compile(r.clone(), &r.identity, &r.policy, budget))
}

fn compiled_v2(r: &ComposeRequestV2) -> String {
    describe(compile_v2(
        r.clone(),
        &r.text.identity,
        &r.text.policy,
        &TestBudget,
    ))
}

const WINDOW: &str = "Window: Draft\nQuarterly plan\nRevenue grew 12 percent.";

fn window_evidence() -> Evidence {
    Evidence {
        id: "window".into(),
        method: "window_ax".into(),
        source_identity: "window:window".into(),
        consent_revision: 1,
        age_ms: 0,
        bounds: "visible".into(),
        truncated: false,
        text: WINDOW.into(),
    }
}

fn with_context(mut r: ComposeRequestV1) -> ComposeRequestV1 {
    r.controls.context_scope = ContextScope::ActiveWindow;
    r.evidence = vec![window_evidence()];
    r
}

fn with_mappings(mut r: ComposeRequestV1) -> ComposeRequestV1 {
    let reference = MappingRef {
        mapping_id: "mapping".into(),
        version: 3,
    };
    r.request.text = "Use JSON Web Token for the bottom bar.".into();
    r.definitions = vec![Definition {
        reference: reference.clone(),
        definition: "A signed bearer credential.".into(),
        examples: vec!["send the JWT".into()],
        counterexamples: vec![],
        domain: "software".into(),
        provenance: "personal".into(),
    }];
    r.protected_spans = vec![ProtectedSpan {
        reference,
        original_start: 4,
        original_end: 7,
        baseline_start: 4,
        baseline_end: 18,
        exact_expansion: "JSON Web Token".into(),
    }];
    r
}

fn with_capability(mut r: ComposeRequestV1) -> ComposeRequestV1 {
    r.controls.capability_mode = CapabilityMode::Suggest;
    r.capabilities = vec![Capability {
        id: "calendar.create".into(),
        description: "Create a calendar event.".into(),
        parameter_schema: r#"{"type":"object"}"#.into(),
        availability: "available".into(),
        destination_binding: "none".into(),
    }];
    r
}

fn command(
    spoken: &str,
    evidence: Evidence,
    grounding: Option<ReplyGrounding>,
    destination: Option<DestinationContext>,
) -> ComposeRequestV1 {
    let mut r = input();
    r.request.intent = Intent::FluentWriting;
    r.request.text = spoken.into();
    r.controls.context_scope = ContextScope::ActiveWindow;
    let end = evidence.text.len() as u32;
    let source = evidence.id.clone();
    r.evidence = vec![evidence];
    r.request.reply_task = Some(ReplyTaskData {
        source_context_id: source,
        source_kind: ReplySourceKind::Unknown,
        chosen_start: 0,
        chosen_end: end,
        selection: ReplyMessageSelection::UserSelectedSpan,
        user_response_instruction: spoken.into(),
        stance: ReplyStance::Custom,
        stance_provenance: ReplyStanceProvenance::ExplicitUserChoice,
        custom_stance: Some(SPOKEN_STANCE.into()),
        grounding,
        destination,
    });
    r
}

fn destination() -> DestinationContext {
    DestinationContext {
        field_kind: DestinationFieldKind::MultiLine,
        surface: DestinationSurface::Search,
        app: Some("com.example.Mail".into()),
        field_label: Some("Message".into()),
        field_readable: true,
        caret_known: true,
        text_before_caret: "Hi".into(),
        text_after_caret: String::new(),
        before_clipped: false,
        after_clipped: false,
    }
}

fn image() -> ImageEvidenceV2 {
    ImageEvidenceV2 {
        image_id: "6f1c1b7e-2d1a-4c55-9a51-3f0f5f3b8c11".into(),
        mime: "image/png".into(),
        width: 1200,
        height: 800,
        byte_count: 4096,
        preprocessing_revision: "bounded-png-v1".into(),
        capability_profile_id: "native-vision".into(),
        capability_profile_revision: 1,
        consent_revision: 1,
    }
}

fn v2(mut text: ComposeRequestV1, image_reply: Option<ImageReplyTask>) -> ComposeRequestV2 {
    text.identity.schema_version = 2;
    ComposeRequestV2 {
        text,
        image_evidence: Some(image()),
        capability_profile_revision: 1,
        image_reply,
    }
}

fn image_reply(
    spoken: &str,
    stance: ReplyStance,
    grounding: Option<ReplyGrounding>,
) -> ImageReplyTask {
    ImageReplyTask {
        image_id: image().image_id,
        user_response_instruction: spoken.into(),
        custom_stance: (stance == ReplyStance::Custom).then(|| SPOKEN_STANCE.into()),
        stance,
        grounding,
        destination: None,
    }
}

/// Counts only the system text, and refuses anything longer than `limit` bytes, so a case can
/// force the compact role brief deterministically.
struct SystemLimit(usize);
impl WireBudget for SystemLimit {
    fn count_tokens(&self, policy: &str, _: &str, _: &str, _: &str) -> Option<u32> {
        Some(if policy.len() <= self.0 {
            1
        } else {
            u32::MAX / 2
        })
    }
}

const LEVELS: [Level; 3] = [Level::Low, Level::Medium, Level::High];

fn compile_cases() -> Vec<(String, String)> {
    let mut cases = Vec::new();
    writing_cases(&mut |name, value| cases.push((name, value)));
    perspective_cases(&mut |name, value| cases.push((name, value)));
    command_cases(&mut |name, value| cases.push((name, value)));
    cases
}

/// Plain and Prompt writing at each level, bare and with each kind of selected input.
fn writing_cases(push: &mut dyn FnMut(String, String)) {
    for (intent_name, intent) in [("plain", Intent::FluentWriting), ("prompt", Intent::Prompt)] {
        for level in LEVELS {
            let mut base = input();
            base.request.intent = intent;
            base.controls.level = level;
            let label = |extra: &str| format!("{intent_name} {level:?} {extra}");
            push(label("bare"), compiled_v1(&base, &TestBudget));
            push(
                label("context"),
                compiled_v1(&with_context(base.clone()), &TestBudget),
            );
            push(
                label("mappings"),
                compiled_v1(&with_mappings(base.clone()), &TestBudget),
            );
            push(
                label("capability"),
                compiled_v1(&with_capability(base.clone()), &TestBudget),
            );
            let mut styled = with_context(base.clone());
            styled.effective_style.tone = Tone::Formal;
            styled.effective_style.format = Format::Bullets;
            styled.effective_style.length = Length::Concise;
            styled.effective_style.locale = "en-GB".into();
            styled.request.clarification = Some("Keep it to one line.".into());
            push(label("styled"), compiled_v1(&styled, &TestBudget));
            push(label("image"), compiled_v2(&v2(base.clone(), None)));
        }
    }
}

/// Built-in and custom roles at each level, with the full and the compact brief.
fn perspective_cases(push: &mut dyn FnMut(String, String)) {
    for level in LEVELS {
        for perspective in [
            Perspective::SoftwareEngineer,
            Perspective::Physician,
            Perspective::Writer,
        ] {
            let mut r = input();
            r.controls.level = level;
            r.controls.perspective = perspective;
            r.request.text = "Make the login page load faster on slow phones and add tests.".into();
            push(
                format!("prompt {level:?} {perspective:?}"),
                compiled_v1(&r, &TestBudget),
            );
            let full = match compile(r.clone(), &r.identity, &r.policy, &TestBudget) {
                Ok(Compilation::Prepared(c)) => c.policy().len(),
                _ => panic!("must compile"),
            };
            push(
                format!("prompt {level:?} {perspective:?} compact"),
                compiled_v1(&r, &SystemLimit(full - 1)),
            );
        }
        let mut custom = input();
        custom.controls.level = level;
        custom.controls.perspective = Perspective::Custom;
        custom.controls.custom_role = Some(custom_role());
        push(
            format!("prompt {level:?} custom"),
            compiled_v1(&custom, &TestBudget),
        );
        push(
            format!("prompt {level:?} custom too small"),
            compiled_v1(&custom, &SystemLimit(10)),
        );
    }
}

/// Spoken Commands over window text, grounding, destination and screenshots, then bypasses.
fn command_cases(push: &mut dyn FnMut(String, String)) {
    let thread = Evidence {
        id: "thread".into(),
        text: GROUNDED_THREAD.into(),
        ..window_evidence()
    };
    push(
        "command window".into(),
        compiled_v1(
            &command("summarize this", window_evidence(), None, None),
            &TestBudget,
        ),
    );
    push(
        "command grounded".into(),
        compiled_v1(
            &command(
                "reply to this",
                thread.clone(),
                Some(grounding_for_thread()),
                None,
            ),
            &TestBudget,
        ),
    );
    push(
        "command destination".into(),
        compiled_v1(
            &command(
                "reply to this",
                thread.clone(),
                Some(grounding_for_thread()),
                Some(destination()),
            ),
            &TestBudget,
        ),
    );
    push(
        "command window with image".into(),
        compiled_v2(&v2(
            command("summarize this", window_evidence(), None, None),
            None,
        )),
    );
    let mut image_only = input();
    image_only.request.intent = Intent::FluentWriting;
    image_only.request.text = "what is on this slide".into();
    push(
        "command image only".into(),
        compiled_v2(&v2(
            image_only.clone(),
            Some(image_reply(
                "what is on this slide",
                ReplyStance::Custom,
                None,
            )),
        )),
    );
    push(
        "image reply decline".into(),
        compiled_v2(&v2(
            image_only.clone(),
            Some(image_reply(
                "what is on this slide",
                ReplyStance::Decline,
                None,
            )),
        )),
    );
    let mut grounded_image = with_context(image_only.clone());
    grounded_image.evidence = vec![thread];
    push(
        "image reply grounded".into(),
        compiled_v2(&v2(
            grounded_image,
            Some(image_reply(
                "what is on this slide",
                ReplyStance::Decline,
                Some(grounding_for_thread()),
            )),
        )),
    );
    let mut literal = input();
    literal.controls.literal = true;
    push("literal".into(), compiled_v1(&literal, &TestBudget));
    let mut dictate = input();
    dictate.controls.mode = Mode::Dictate;
    push("dictate".into(), compiled_v1(&dictate, &TestBudget));
    let mut phrase = input();
    phrase.request.exact_code_phrase = true;
    push(
        "exact code phrase".into(),
        compiled_v1(&phrase, &TestBudget),
    );
    phrase.request.rewrite_expanded_prompt = true;
    push(
        "expanded code phrase".into(),
        compiled_v1(&phrase, &TestBudget),
    );
}

fn validated(c: &Compiled, result: &ModelResultV1) -> String {
    match check(c, result.clone()) {
        Ok(v) => {
            let rendered = serde_json::json!({
                "result": v.result,
                "final_text": v.final_text,
                "receipt": v.receipt,
                "choices": v.choices,
                "addition_spans": v.addition_spans,
            });
            digest(rendered.to_string().as_bytes())
        }
        Err(error) => format!("error {error:?}"),
    }
}

fn validate_cases() -> Vec<(String, String)> {
    let mut cases = Vec::new();
    let mut high = with_context(input());
    high.controls.level = Level::High;
    let c = prepared(high);
    let mut result = proposed(
        "Keep the bottom bar visible. Suggested approach: pin it with CSS.",
        ResolvedPerspective::Neutral,
    );
    if let ModelResultV1::Proposed {
        additions,
        used_context_ids,
        assumptions,
        change_categories,
        ..
    } = &mut result
    {
        additions.push(Addition {
            id: "a".into(),
            category: AdditionCategory::Method,
            text: "Suggested approach: pin it with CSS.".into(),
            occurrence: 1,
            rationale: "Names a method.".into(),
        });
        used_context_ids.push("window".into());
        assumptions.push("The bar is a web element.".into());
        change_categories.push(ChangeCategory::SuggestedApproach);
    }
    cases.push(("proposed high".to_owned(), validated(&c, &result)));
    let mappings = prepared(with_mappings(input()));
    let token = mappings.markers[0].token.clone();
    let mut restored = proposed(
        &format!("Use {token} for the 3 mm bottom bar."),
        ResolvedPerspective::Neutral,
    );
    if let ModelResultV1::Proposed {
        applied_mapping_refs,
        ..
    } = &mut restored
    {
        applied_mapping_refs.push(MappingRef {
            mapping_id: "mapping".into(),
            version: 3,
        });
    }
    cases.push((
        "proposed mappings".to_owned(),
        validated(&mappings, &restored),
    ));
    let plain = prepared(input());
    cases.push((
        "unchanged".to_owned(),
        validated(
            &plain,
            &ModelResultV1::Unchanged {
                resolved_perspective: ResolvedPerspective::Neutral,
                reason_code: UnchangedReason::AlreadyClear,
            },
        ),
    ));
    cases.push((
        "needs choice".to_owned(),
        validated(
            &prepared(with_context(input())),
            &ModelResultV1::NeedsChoice {
                question: "Which bar?".into(),
                choices: vec![
                    Choice {
                        interpretation: "The bottom navigation bar.".into(),
                        evidence_refs: vec!["window".into()],
                    },
                    Choice {
                        interpretation: "The progress bar.".into(),
                        evidence_refs: vec![],
                    },
                ],
            },
        ),
    ));
    cases.push((
        "unavailable".to_owned(),
        validated(
            &plain,
            &ModelResultV1::Unavailable {
                reason_code: UnavailableReason::InsufficientContext,
            },
        ),
    ));
    cases.push((
        "auto perspective".to_owned(),
        validated(
            &plain,
            &proposed("Keep it.", ResolvedPerspective::Physician),
        ),
    ));
    cases
}

fn render(cases: &[(String, String)]) -> String {
    cases
        .iter()
        .map(|(name, value)| format!("{name}: {value}\n"))
        .collect()
}

/// With `JARGON_BLESS_GOLDEN=1`, rewrites the pinned block in this file to the
/// current output instead of comparing; run once after an intended wire change.
fn pinned(name: &str, actual: &str, expected: &str) {
    if std::env::var_os("JARGON_BLESS_GOLDEN").is_none() {
        assert_eq!(actual, expected);
        return;
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/golden_cases.rs");
    let source = std::fs::read_to_string(path).unwrap();
    let open = format!("const {name}: &str = concat!(\n");
    let start = source.find(&open).unwrap() + open.len();
    let end = start + source[start..].find("\n);").unwrap() + 1;
    let body: String = actual
        .lines()
        .map(|line| format!("    {:?},\n", format!("{line}\n")))
        .collect();
    std::fs::write(
        path,
        format!("{}{body}{}", &source[..start], &source[end..]),
    )
    .unwrap();
}

#[test]
fn compiled_wire_is_byte_identical_to_the_pinned_digests() {
    pinned("COMPILE_GOLDEN", &render(&compile_cases()), COMPILE_GOLDEN);
}

#[test]
fn validation_output_is_byte_identical_to_the_pinned_digests() {
    pinned(
        "VALIDATE_GOLDEN",
        &render(&validate_cases()),
        VALIDATE_GOLDEN,
    );
}

const COMPILE_GOLDEN: &str = concat!(
    "plain Low bare: policy a2e0b847a17ba8a6 payload a1ebfe2a5e97a7cc schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "plain Low context: policy a2e0b847a17ba8a6 payload b89da9d4b708355a schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "plain Low mappings: policy a2e0b847a17ba8a6 payload 0880055406ddf1b1 schema 5173d4b69f2b5495 portable 32ce863575ac8a97\n",
    "plain Low capability: policy a2e0b847a17ba8a6 payload 110866b2c4989580 schema 207a10ef6f5fe84d portable cbadeabc86d68f85\n",
    "plain Low styled: policy a2e0b847a17ba8a6 payload a3955de4f83664e6 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "plain Low image: policy a2e0b847a17ba8a6 payload 21c375f3f113d11f schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "plain Medium bare: policy a2e0b847a17ba8a6 payload a4594dfe50ae3533 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "plain Medium context: policy a2e0b847a17ba8a6 payload 9601aab275d876b5 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "plain Medium mappings: policy a2e0b847a17ba8a6 payload a246e99fc6818c68 schema 5173d4b69f2b5495 portable 32ce863575ac8a97\n",
    "plain Medium capability: policy a2e0b847a17ba8a6 payload 4632491766cb152f schema 207a10ef6f5fe84d portable cbadeabc86d68f85\n",
    "plain Medium styled: policy a2e0b847a17ba8a6 payload c3ae912c926c840d schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "plain Medium image: policy a2e0b847a17ba8a6 payload 6554d215d2d1754e schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "plain High bare: policy a2e0b847a17ba8a6 payload 28748877d489e586 schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "plain High context: policy a2e0b847a17ba8a6 payload e3be47ea6fa1f88c schema ed4bc38fadadbe3a portable 5f46e26a9b41398f\n",
    "plain High mappings: policy a2e0b847a17ba8a6 payload 4b3e732eecc475eb schema 7b8cb233ee4b77d4 portable e65ac718b33545cd\n",
    "plain High capability: policy a2e0b847a17ba8a6 payload c4292b4230a0eb92 schema 8db1cd63da9dfd30 portable e5240b0b94c8cd4f\n",
    "plain High styled: policy a2e0b847a17ba8a6 payload e405d46e86c85c58 schema ed4bc38fadadbe3a portable 5f46e26a9b41398f\n",
    "plain High image: policy a2e0b847a17ba8a6 payload 2913a81aad37404b schema ed4bc38fadadbe3a portable 5f46e26a9b41398f\n",
    "prompt Low bare: policy 425b1ab186815da9 payload 81f2f858ca07049d schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low context: policy 425b1ab186815da9 payload 2dcff0bf36b7e05f schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "prompt Low mappings: policy 425b1ab186815da9 payload 9d8b3db96956996a schema 5173d4b69f2b5495 portable 32ce863575ac8a97\n",
    "prompt Low capability: policy 425b1ab186815da9 payload 8f142c3afd342e81 schema 207a10ef6f5fe84d portable cbadeabc86d68f85\n",
    "prompt Low styled: policy 425b1ab186815da9 payload feda1123818d066d schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "prompt Low image: policy 425b1ab186815da9 payload 0de9cdf898c70b8e schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "prompt Medium bare: policy 425b1ab186815da9 payload f909605da0d76ef8 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium context: policy 425b1ab186815da9 payload 5c0bef71a863248e schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "prompt Medium mappings: policy 425b1ab186815da9 payload fdbc6bf655031295 schema 5173d4b69f2b5495 portable 32ce863575ac8a97\n",
    "prompt Medium capability: policy 425b1ab186815da9 payload 0f762baa1b60ed74 schema 207a10ef6f5fe84d portable cbadeabc86d68f85\n",
    "prompt Medium styled: policy 425b1ab186815da9 payload 678e2cf84d50533c schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "prompt Medium image: policy 425b1ab186815da9 payload 7ce8cf489735cfe1 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "prompt High bare: policy 425b1ab186815da9 payload eccdcbfdd3b4ddf1 schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High context: policy 425b1ab186815da9 payload 45a3cce030937a8b schema ed4bc38fadadbe3a portable 5f46e26a9b41398f\n",
    "prompt High mappings: policy 425b1ab186815da9 payload cef9d12af9df8176 schema 7b8cb233ee4b77d4 portable e65ac718b33545cd\n",
    "prompt High capability: policy 425b1ab186815da9 payload 9d5749d6fb05c4bd schema 8db1cd63da9dfd30 portable e5240b0b94c8cd4f\n",
    "prompt High styled: policy 425b1ab186815da9 payload 8a2376802c734131 schema ed4bc38fadadbe3a portable 5f46e26a9b41398f\n",
    "prompt High image: policy 425b1ab186815da9 payload 08bcacf42e404c08 schema ed4bc38fadadbe3a portable 5f46e26a9b41398f\n",
    "prompt Low SoftwareEngineer: policy 52d596b5d5f1ba8a payload fb2d5aea9c095e17 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low SoftwareEngineer compact: policy 09c558bc0fbee7ab payload fb2d5aea9c095e17 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low Physician: policy 266a4af925a18ffe payload 2c5e2be490f590e0 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low Physician compact: policy a4783d16caa1a8bf payload 2c5e2be490f590e0 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low Writer: policy bcbfa1b19c78fc77 payload 3e58f01e34c18ad5 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low Writer compact: policy d310e933e55543cb payload 3e58f01e34c18ad5 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low custom: policy e66d7b665eb12220 payload 774ce336fd9dd1da schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Low custom too small: error Budget(\"custom role\")\n",
    "prompt Medium SoftwareEngineer: policy 52d596b5d5f1ba8a payload d9e8da21519be082 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium SoftwareEngineer compact: policy 09c558bc0fbee7ab payload d9e8da21519be082 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium Physician: policy 266a4af925a18ffe payload cae6ffc6135fd9dd schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium Physician compact: policy a4783d16caa1a8bf payload cae6ffc6135fd9dd schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium Writer: policy bcbfa1b19c78fc77 payload 2bac61c4d3895de6 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium Writer compact: policy d310e933e55543cb payload 2bac61c4d3895de6 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium custom: policy e66d7b665eb12220 payload 442d10a271806ed1 schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
    "prompt Medium custom too small: error Budget(\"custom role\")\n",
    "prompt High SoftwareEngineer: policy 7b05c6874ff0b324 payload 4040604455efcb6b schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High SoftwareEngineer compact: policy 09c558bc0fbee7ab payload 4040604455efcb6b schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High Physician: policy 266a4af925a18ffe payload 91dcbf53775aa15c schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High Physician compact: policy a4783d16caa1a8bf payload 91dcbf53775aa15c schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High Writer: policy a117cd26412f30a1 payload ddf7bcb28d58bea9 schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High Writer compact: policy d310e933e55543cb payload ddf7bcb28d58bea9 schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High custom: policy e66d7b665eb12220 payload 032fc2626f6e53ec schema 69248258f9575a5f portable b999cb35205e5e23\n",
    "prompt High custom too small: error Budget(\"custom role\")\n",
    "command window: policy a2e0b847a17ba8a6 payload 8ea27240b2e72531 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "command grounded: policy 3b08260b3fa31d87 payload 0bd86acb44dd6d1b schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "command destination: policy 24e4cce887f0d4ab payload b038ed9282cca731 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "command window with image: policy f8faa18e55030108 payload bfd5415cc1c09068 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "command image only: policy f8faa18e55030108 payload f507418aa60f6a6b schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "image reply decline: policy a2e0b847a17ba8a6 payload 1f27f717a3494ea7 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "image reply grounded: policy 3b08260b3fa31d87 payload 9c6efae1dd06bce1 schema eb8eaa7c8a7b5be9 portable d3b26c19a33f97d5\n",
    "literal: bypass literal 84d3201de4e24e71\n",
    "dictate: bypass dictate 84d3201de4e24e71\n",
    "exact code phrase: bypass exact_code_phrase 84d3201de4e24e71\n",
    "expanded code phrase: policy 425b1ab186815da9 payload 81f2f858ca07049d schema 1854eef44e2c30f6 portable cbbca82f86542dad\n",
);
const VALIDATE_GOLDEN: &str = concat!(
    "proposed high: 4f60d944f42bebf9\n",
    "proposed mappings: 5a8c15e740ec2971\n",
    "unchanged: 3dcf262e1c8263d6\n",
    "needs choice: da07741359123ca0\n",
    "unavailable: 0017be095f0c6e82\n",
    "auto perspective: 84795fd758a148fa\n",
);
