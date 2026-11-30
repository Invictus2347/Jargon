//! The result schema is derived from the request: outputs the validator would reject are
//! impossible to write, while the validator and `ModelResultV1` stay the authority.
use super::*;
use serde_json::Value;

fn schemas(configure: impl FnOnce(&mut ComposeRequestV1)) -> (Value, Value) {
    let mut request = input();
    configure(&mut request);
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let Compilation::Prepared(compiled) =
        compile(request, &identity, &policy, &TestBudget).unwrap()
    else {
        panic!("expected model request")
    };
    (
        serde_json::from_str(compiled.result_schema()).unwrap(),
        serde_json::from_str(compiled.portable_result_schema()).unwrap(),
    )
}

fn proposed(schema: &Value) -> &Value {
    schema["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["properties"]["status"]["enum"] == serde_json::json!(["proposed"]))
        .unwrap()
}

fn cap(schema: &Value, field: &str) -> Option<u64> {
    proposed(schema)["properties"][field]["maxItems"].as_u64()
}

fn definition(id: &str) -> Definition {
    Definition {
        reference: MappingRef {
            mapping_id: id.into(),
            version: 1,
        },
        definition: "a team term".into(),
        examples: vec![],
        counterexamples: vec![],
        domain: "team".into(),
        provenance: "personal".into(),
    }
}

#[test]
fn a_bare_medium_request_caps_every_optional_array_at_zero() {
    let (narrow, portable) = schemas(|r| r.controls.level = Level::Medium);
    for field in [
        "applied_mapping_refs",
        "used_context_ids",
        "additions",
        "capability_suggestions",
    ] {
        assert_eq!(cap(&narrow, field), Some(0), "{field}");
        assert_eq!(cap(&portable, field), None, "{field} portable");
    }
    // Free fields stay open.
    for field in ["assumptions", "warnings", "change_categories"] {
        assert_eq!(cap(&narrow, field), None, "{field}");
    }
    let categories = &proposed(&narrow)["properties"]["change_categories"]["items"]["enum"];
    assert!(categories.as_array().unwrap().len() == 6);
    assert!(!categories.to_string().contains("suggested_approach"));
    // Definitions only the capped arrays used are gone from the narrowed form.
    let defs = narrow["definitions"].as_object().unwrap();
    for gone in [
        "Addition",
        "MappingRef",
        "CapabilitySuggestion",
        "AdditionCategory",
    ] {
        assert!(!defs.contains_key(gone), "{gone}");
    }
    assert!(defs.contains_key("ChangeCategory") || narrow.to_string().contains("terminology"));
    assert!(defs.contains_key("ResolvedPerspective"));
    assert!(portable["definitions"]["Addition"].is_object());
    // The portable form keeps the shared definition.
    assert_eq!(
        proposed(&portable)["properties"]["change_categories"]["items"]["$ref"],
        "#/definitions/ChangeCategory"
    );
}

#[test]
fn high_allows_additions_and_describes_the_span_rule() {
    let (narrow, portable) = schemas(|r| r.controls.level = Level::High);
    for schema in [&narrow, &portable] {
        assert_eq!(cap(schema, "additions"), None);
        let description = proposed(schema)["properties"]["additions"]["description"]
            .as_str()
            .unwrap();
        assert!(description.contains("Suggested "));
        assert!(
            schema["definitions"]["Addition"]["properties"]["text"]["description"]
                .as_str()
                .unwrap()
                .contains("Exact copy")
        );
    }
    // Still empty where nothing was supplied.
    assert_eq!(cap(&narrow, "applied_mapping_refs"), Some(0));
    let categories = &proposed(&narrow)["properties"]["change_categories"]["items"];
    assert_eq!(categories["$ref"], "#/definitions/ChangeCategory");
}

#[test]
fn supplied_definitions_capabilities_and_context_lift_their_own_caps_only() {
    let (narrow, _) = schemas(|r| {
        r.controls.level = Level::Medium;
        r.definitions = vec![definition("team-term")];
    });
    assert_eq!(cap(&narrow, "applied_mapping_refs"), None);
    assert_eq!(cap(&narrow, "used_context_ids"), Some(0));
    assert_eq!(cap(&narrow, "capability_suggestions"), Some(0));
    assert_eq!(cap(&narrow, "additions"), Some(0));
}

#[test]
fn schema_is_derived_not_stored_and_the_model_type_is_unchanged() {
    // The derived schema is a narrowing of the canonical one: same variants and fields.
    let canonical = serde_json::to_value(schemars::schema_for!(ModelResultV1)).unwrap();
    let (narrow, portable) = schemas(|_| {});
    for derived in [&narrow, &portable] {
        assert_eq!(
            derived["oneOf"].as_array().unwrap().len(),
            canonical["oneOf"].as_array().unwrap().len()
        );
        assert_eq!(
            proposed(derived)["required"],
            proposed(&canonical)["required"]
        );
        assert_eq!(
            proposed(derived)["properties"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            proposed(&canonical)["properties"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>()
        );
    }
    // And the validator still rejects what the narrowed schema forbids.
    let mut request = input();
    request.controls.level = Level::Medium;
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let Compilation::Prepared(compiled) =
        compile(request, &identity, &policy, &TestBudget).unwrap()
    else {
        panic!("expected model request")
    };
    let invented = r#"{"status":"proposed","text":"Keep the bottom bar visible.","change_categories":[],"applied_mapping_refs":[{"mapping_id":"interface_pill","version":1}],"used_context_ids":[],"resolved_perspective":"neutral","additions":[],"assumptions":[],"warnings":[],"capability_suggestions":[]}"#;
    assert_eq!(
        validate(&compiled, invented, &identity, &policy, &NoCapabilities).err(),
        Some(CompileError::UnknownReference)
    );
}

/// Replies recorded from qwen2.5:3b on Ollama 0.13.5 for the request below, first
/// under the complete union, then under the proposal schema.
const RECORDED_UNION_REPLY: &str = r#"{"choices":[{"evidence_refs":[],"interpretation":"Please keep the bottom bar visible."}],"question":"","status":"needs_choice"}"#;
const RECORDED_PROPOSAL_REPLY: &str = r#"{"additions":[],"applied_mapping_refs":[],"assumptions":["The user is requesting to maintain the visibility of a bottom bar in an application or interface."],"capability_suggestions":[],"change_categories":[],"resolved_perspective":"neutral","status":"proposed","text":"Please keep the bottom bar visible.","used_context_ids":[],"warnings":[]}"#;

#[test]
fn the_proposal_schema_admits_only_the_narrowed_proposal_and_validation_is_unchanged() {
    let mut request = input();
    request.request.intent = Intent::FluentWriting;
    request.request.text = "Please keep the bottm bar visible.".into();
    let compiled = prepared(request.clone());
    let narrow: Value = serde_json::from_str(compiled.result_schema()).unwrap();
    let proposal: Value =
        serde_json::from_str(&proposal_schema(compiled.result_schema()).unwrap()).unwrap();
    assert!(proposal.get("oneOf").is_none());
    assert_eq!(proposal["properties"], proposed(&narrow)["properties"]);
    assert_eq!(proposal["required"], proposed(&narrow)["required"]);
    assert_eq!(proposal["additionalProperties"], false);
    // Only definitions the proposal refers to are kept.
    let definitions = proposal["definitions"].as_object().unwrap();
    assert_eq!(
        definitions.keys().collect::<Vec<_>>(),
        ["ResolvedPerspective"]
    );
    assert!(proposal_schema("{}").is_none());

    // The recorded union reply chose an outcome the proposal schema does not admit,
    // and the validator refuses it exactly as before.
    let union: Value = serde_json::from_str(RECORDED_UNION_REPLY).unwrap();
    assert_ne!(
        proposal["properties"]["status"]["enum"],
        serde_json::json!([union["status"]])
    );
    let (identity, policy) = (&request.identity, &request.policy);
    assert_eq!(
        validate(
            &compiled,
            RECORDED_UNION_REPLY,
            identity,
            policy,
            &NoCapabilities
        )
        .err(),
        Some(CompileError::InvalidResult)
    );
    let validated = validate(
        &compiled,
        RECORDED_PROPOSAL_REPLY,
        identity,
        policy,
        &NoCapabilities,
    )
    .unwrap();
    assert_eq!(
        validated.final_text.as_deref(),
        Some("Please keep the bottom bar visible.")
    );
    assert!(validated.receipt.requires_review);
    assert!(validated
        .receipt
        .material_flags
        .contains(&"assumptions_require_review".to_string()));
}
