use super::*;
use crate::test_support::{keep_alive, serve, serve_with, MemoryKeys, SavedKeys, Server};
use crate::{
    service::{Preparation, Prepared},
    ConsentGrant, DataClass, IMAGE_PREPROCESSING_REVISION, PROFILE_REVISION,
};
use jargon_compose::*;
use jargon_sync::CancellationToken;
use std::time::Instant;

mod golden;
mod image_cases;

const SECRET: &str = "test-key-not-real";

async fn server(status: u16, response: Value, delay: Duration, redirect: bool) -> Server {
    serve("/v1/messages", status, response, delay, redirect).await
}
/// A reply from the default model, which answers in structured-output form.
fn reply(result: Value) -> Value {
    json!({"id":"msg_mock","type":"message","role":"assistant","model":MODEL,
        "stop_reason":"end_turn","content":[{"type":"text","text":json!({"result": result}).to_string()}],
        "usage":{"input_tokens":100,"output_tokens":24}})
}
fn unchanged() -> Value {
    json!({"status":"unchanged","reason_code":"already_clear","resolved_perspective":"neutral"})
}
fn setup(server: &Server) -> Service<Anthropic> {
    let profile = Profile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: PROFILE_REVISION,
        model: None,
        capabilities: None,
    };
    let service = Service::<Anthropic>::create(
        profile.clone(),
        Arc::new(MemoryKeys::default()),
        Http::local(server.url.clone(), Duration::from_millis(300)).unwrap(),
    )
    .unwrap();
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    service
        .grant_consent(ConsentGrant {
            revision: 1,
            profile_id: profile.profile_id,
            profile_revision: PROFILE_REVISION,
            origin: ORIGIN.into(),
            model: MODEL.into(),
            classes: BTreeSet::from([DataClass::Request, DataClass::Preferences]),
        })
        .unwrap();
    service
}
/// The protocol and the shape of a request to the default model.
fn default_shape() -> (Anthropic, Shape) {
    (
        Service::<Anthropic>::protocol(),
        Shape {
            model: MODEL.into(),
            capabilities: DEFAULT_CAPABILITIES,
        },
    )
}
fn request(connection: Connection) -> ComposeRequestV1 {
    let source = RuleRef {
        source: RuleSource::Neutral,
        id: "test".into(),
        revision: 1,
    };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "test-session".into(),
            revision_id: 1,
            generation: 1,
            attempt_id: uuid::Uuid::new_v4().to_string(),
        },
        policy: PolicyStamp {
            built_in_policy_version: POLICY_VERSION.into(),
            perspective_policy_version: jargon_compose::PERSPECTIVE_POLICY_VERSION.into(),
            workspace_policy_digest: "personal".into(),
            consent_revision: 1,
        },
        request: Request {
            reply_task: None,
            original_revision_id: 1,
            baseline_revision_id: 1,
            text: "Keep the bottom bar visible.".into(),
            clarification: None,
            intent: Intent::FluentWriting,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
        },
        controls: Controls {
            mode: Mode::Jargonize,
            literal: false,
            mappings_enabled: true,
            level: Level::Low,
            perspective: Perspective::Auto,
            capability_mode: CapabilityMode::Off,
            context_scope: ContextScope::Off,
            custom_role: None,
        },
        effective_style: EffectiveStyle {
            tone: Tone::Preserve,
            format: Format::Preserve,
            length: Length::Preserve,
            locale: "en-US".into(),
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        },
        definitions: vec![],
        protected_spans: vec![],
        evidence: vec![],
        capabilities: vec![],
        connection,
    }
}
fn prepare(service: &Service<Anthropic>) -> (Prepared<Anthropic>, Identity, PolicyStamp) {
    prepare_at(service, 1)
}
fn prepare_at(
    service: &Service<Anthropic>,
    consent_revision: u32,
) -> (Prepared<Anthropic>, Identity, PolicyStamp) {
    let mut request = request(service.connection().unwrap());
    request.policy.consent_revision = consent_revision;
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let Preparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .unwrap()
    else {
        panic!("expected rewrite");
    };
    (*prepared, identity, policy)
}
#[tokio::test]
async fn exact_preview_headers_and_native_review() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let (prepared, identity, policy) = prepare(&service);
    let preview = prepared.preview();
    assert_eq!(preview.origin, ORIGIN);
    assert_eq!(preview.model, MODEL);
    assert!(!preview.exact_json.contains(SECRET));
    assert!(preview.conservative_input_tokens >= preview.wire_bytes as u32);
    let response = service
        .dispatch(prepared, &preview.preview_id)
        .await
        .unwrap();
    assert_eq!(response.input_tokens, Some(100));
    let validated = response
        .validate(&identity, &policy, &NoCapabilities)
        .unwrap();
    assert!(validated.final_text.is_some());
    let rows = server.received(1).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, preview.exact_json.as_bytes());
    let headers = rows[0].0.to_ascii_lowercase();
    assert!(headers.contains("post /v1/messages http/1.1"));
    assert!(headers.contains("anthropic-version: 2023-06-01"));
    assert!(headers.contains("x-api-key: test-key-not-real"));
    let wire: Value = serde_json::from_slice(&rows[0].1).unwrap();
    assert_eq!(wire["model"], MODEL);
    assert_eq!(wire["stream"], false);
    assert!(wire.get("tools").is_none());
    assert!(wire.get("anthropic_beta").is_none());
}
async fn prompt_wire(perspective: Perspective, custom_role: Option<CustomRole>) -> (Value, String) {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let mut request = request(service.connection().unwrap());
    request.request.intent = Intent::Prompt;
    request.controls.perspective = perspective;
    request.controls.custom_role = custom_role;
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let Preparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .unwrap()
    else {
        panic!("expected rewrite");
    };
    let preview = prepared.preview();
    service
        .dispatch(*prepared, &preview.preview_id)
        .await
        .unwrap();
    let rows = server.received(1).await;
    assert_eq!(rows.len(), 1);
    // The bytes the mock server received are exactly the reviewed preview.
    assert_eq!(rows[0].1, preview.exact_json.as_bytes());
    (
        serde_json::from_slice(&rows[0].1).unwrap(),
        preview.exact_json,
    )
}
#[tokio::test]
async fn prompt_builtin_role_brief_reaches_the_wire_system_field() {
    let (wire, _) = prompt_wire(Perspective::Lawyer, None).await;
    let system = wire["system"].as_str().unwrap();
    assert!(system.starts_with(jargon_compose::POLICY));
    assert!(system.contains(builtin_role_brief(Perspective::Lawyer).unwrap()));
    let user = wire["messages"][0]["content"].as_str().unwrap();
    assert!(!user.contains(builtin_role_brief(Perspective::Lawyer).unwrap()));
    assert!(user.contains("\"intent\":\"prompt\""));
}
#[tokio::test]
async fn prompt_custom_role_reaches_the_wire_system_field_only() {
    let role = CustomRole {
        id: "tax-advisor".into(),
        name: "Tax advisor".into(),
        prompt: "Always name the tax year and filing status.".into(),
    };
    let (wire, _) = prompt_wire(Perspective::Custom, Some(role.clone())).await;
    let system = wire["system"].as_str().unwrap();
    assert!(system.starts_with(jargon_compose::POLICY));
    assert!(system.contains(&role.prompt));
    assert!(system.contains(&role.name));
    let user = wire["messages"][0]["content"].as_str().unwrap();
    assert!(!user.contains(&role.prompt));
    // The payload carries only the role name; the prompt text stays in system.
    assert!(user.contains("\"custom_role_name\":\"Tax advisor\""));
}
#[tokio::test]
async fn non_prompt_intent_sends_no_role_brief() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let mut request = request(service.connection().unwrap());
    request.controls.perspective = Perspective::Lawyer;
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let Preparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .unwrap()
    else {
        panic!("expected rewrite");
    };
    let preview = prepared.preview();
    assert!(!preview
        .exact_json
        .contains(&builtin_role_brief(Perspective::Lawyer).unwrap()[..60]));
}
#[tokio::test]
async fn preview_and_consent_are_required_before_network() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let (prepared, _, _) = prepare(&service);
    assert_eq!(
        service
            .dispatch(prepared, "wrong")
            .await
            .err()
            .unwrap()
            .code,
        ErrorCode::PreviewMismatch
    );
    let (prepared, _, _) = prepare(&service);
    service.revoke_consent().unwrap();
    let id = prepared.preview().preview_id;
    assert_eq!(
        service.dispatch(prepared, &id).await.err().unwrap().code,
        ErrorCode::Cancelled
    );
    assert!(server.requests.lock().unwrap().is_empty());
}
#[tokio::test]
async fn cancellation_after_send_never_returns_review() {
    let server = server(200, reply(unchanged()), Duration::from_millis(150), false).await;
    let service = setup(&server);
    let (prepared, _, _) = prepare(&service);
    let id = prepared.preview().preview_id;
    let running = tokio::spawn({
        let service = service.clone();
        async move { service.dispatch(prepared, &id).await }
    });
    assert_eq!(server.received(1).await.len(), 1);
    service.cancel_current().unwrap();
    let error = running.await.unwrap().err().unwrap();
    assert_eq!(error.code, ErrorCode::Cancelled);
    assert!(error.usage_may_have_been_charged);
}
#[tokio::test]
async fn errors_and_untrusted_content_fail_closed_without_retry() {
    for (status, response, redirect, expected) in [
        (
            401,
            json!({"error":{"type":"authentication_error"}}),
            false,
            ErrorCode::Authentication,
        ),
        (
            429,
            json!({"error":{"type":"rate_limit_error"}}),
            false,
            ErrorCode::RateLimited,
        ),
        (
            500,
            json!({"error":{"type":"api_error"}}),
            false,
            ErrorCode::ProviderUnavailable,
        ),
        (302, json!({}), true, ErrorCode::RedirectRejected),
        (
            200,
            json!({"type":"message","role":"assistant","model":MODEL,"stop_reason":"max_tokens","content":[{"type":"text","text":unchanged().to_string()}]}),
            false,
            ErrorCode::TruncatedResponse,
        ),
        (
            200,
            json!({"type":"message","role":"assistant","model":MODEL,"stop_reason":"refusal","content":[]}),
            false,
            ErrorCode::Refused,
        ),
        (
            200,
            json!({"type":"message","role":"assistant","model":MODEL,"stop_reason":"end_turn","content":[{"type":"tool_use","name":"foo"}]}),
            false,
            ErrorCode::MalformedResponse,
        ),
        (
            200,
            json!({"type":"message","role":"assistant","model":MODEL,"stop_reason":"end_turn","content":[{"type":"text","text":"not json"}]}),
            false,
            ErrorCode::MalformedResponse,
        ),
        (
            200,
            json!({"type":"message","role":"assistant","model":"other","stop_reason":"end_turn","content":[]}),
            false,
            ErrorCode::ModelMismatch,
        ),
    ] {
        let server = server(status, response, Duration::ZERO, redirect).await;
        let service = setup(&server);
        let (prepared, _, _) = prepare(&service);
        let id = prepared.preview().preview_id;
        let error = service.dispatch(prepared, &id).await.err().unwrap();
        assert_eq!(error.code, expected);
        assert!(error.request_may_have_been_received);
        assert_eq!(server.received(1).await.len(), 1);
    }
}
#[tokio::test]
async fn bypass_and_unconsented_data_never_send() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let mut input = request(service.connection().unwrap());
    input.controls.mode = Mode::Dictate;
    assert!(matches!(
        service
            .prepare(
                input.clone(),
                &input.identity,
                &input.policy,
                CancellationToken::new()
            )
            .unwrap(),
        Preparation::Bypass { .. }
    ));
    input.controls.mode = Mode::Jargonize;
    input.definitions.push(Definition {
        reference: MappingRef {
            mapping_id: "secret".into(),
            version: 1,
        },
        definition: "private definition".into(),
        examples: vec![],
        counterexamples: vec![],
        domain: "personal".into(),
        provenance: "test".into(),
    });
    let result = service.prepare(
        input.clone(),
        &input.identity,
        &input.policy,
        CancellationToken::new(),
    );
    assert_eq!(result.err().unwrap().code, ErrorCode::ConsentRequired);
    assert!(server.requests.lock().unwrap().is_empty());
}

#[test]
fn wire_budget_is_revision_bound() {
    let (protocol, shape) = default_shape();
    let budget = crate::service::TextBudget {
        protocol: &protocol,
        shape: &shape,
    };
    assert!(budget
        .count_tokens("policy", "data", "{}", BUDGET_REVISION)
        .is_some());
    assert!(budget
        .count_tokens("policy", "data", "{}", "unknown")
        .is_none());
}

fn grant_for(service: &Service<Anthropic>, revision: u32, model: &str) -> ConsentGrant {
    ConsentGrant {
        revision,
        profile_id: service.snapshot().unwrap().profile_id,
        profile_revision: PROFILE_REVISION,
        origin: ORIGIN.into(),
        model: model.into(),
        classes: BTreeSet::from([DataClass::Request, DataClass::Preferences]),
    }
}

/// A profile that recorded no model (saved before model choice existed, or while
/// the user had not picked one) follows the current default. An explicit pick,
/// including the previous default, is kept and never moved.
#[test]
fn a_saved_profile_without_a_model_follows_the_default_and_a_pick_is_kept() {
    let id = uuid::Uuid::new_v4().to_string();
    let saved: Profile =
        serde_json::from_str(&format!(r#"{{"profileId":"{id}","revision":1}}"#)).unwrap();
    assert_eq!(saved.model, None);
    let service = Service::<Anthropic>::create(
        saved,
        Arc::new(MemoryKeys::default()),
        Http::local(
            "http://127.0.0.1:9/v1/messages".into(),
            Duration::from_secs(1),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(service.model().unwrap(), "claude-haiku-5-5");
    assert_eq!(service.snapshot().unwrap().model, MODEL);
    let picked: Profile = serde_json::from_str(&format!(
        r#"{{"profileId":"{id}","revision":1,"model":"claude-sonnet-4-6"}}"#
    ))
    .unwrap();
    let kept = Service::<Anthropic>::create(
        picked,
        Arc::new(MemoryKeys::default()),
        Http::local(
            "http://127.0.0.1:9/v1/messages".into(),
            Duration::from_secs(1),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(kept.model().unwrap(), "claude-sonnet-4-6");
    let unsafe_model = Profile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: PROFILE_REVISION,
        model: Some("bad model\"".into()),
        capabilities: None,
    };
    assert!(Service::<Anthropic>::create(
        unsafe_model,
        Arc::new(MemoryKeys::default()),
        Http::local(
            "http://127.0.0.1:9/v1/messages".into(),
            Duration::from_secs(1)
        )
        .unwrap(),
    )
    .is_err());
}

#[tokio::test]
async fn choosing_a_model_ends_consent_and_the_request_names_the_new_model() {
    const CHOSEN: &str = "claude-sonnet-5-5";
    let chosen_reply = json!({"id":"msg_mock","type":"message","role":"assistant","model":CHOSEN,
        "stop_reason":"end_turn","content":[{"type":"text","text":unchanged().to_string()}],
        "usage":{"input_tokens":1,"output_tokens":1}});
    let server = server(200, chosen_reply, Duration::ZERO, false).await;
    let service = setup(&server);
    service.set_model(CHOSEN).unwrap();
    assert_eq!(service.snapshot().unwrap().model, CHOSEN);
    assert!(
        service.snapshot().unwrap().consent.is_none(),
        "consent was granted for another model"
    );
    assert_eq!(
        service
            .grant_consent(grant_for(&service, 2, MODEL))
            .unwrap_err()
            .code,
        ErrorCode::ConsentRequired,
        "a grant for the old model must not authorise the new one"
    );
    service
        .grant_consent(grant_for(&service, 2, CHOSEN))
        .unwrap();
    let (prepared, identity, policy) = prepare_at(&service, 2);
    let preview = prepared.preview();
    assert_eq!(preview.model, CHOSEN);
    let response = service
        .dispatch(prepared, &preview.preview_id)
        .await
        .unwrap();
    response
        .validate(&identity, &policy, &NoCapabilities)
        .unwrap();
    let wire: Value = serde_json::from_slice(&server.received(1).await[0].1).unwrap();
    assert_eq!(wire["model"], CHOSEN);
    assert!(service.set_model("not a model").is_err());
}

#[tokio::test]
async fn a_reply_from_another_model_than_requested_is_refused() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    service.set_model("claude-sonnet-5-5").unwrap();
    service
        .grant_consent(grant_for(&service, 2, "claude-sonnet-5-5"))
        .unwrap();
    let (prepared, _, _) = prepare_at(&service, 2);
    let id = prepared.preview().preview_id;
    assert_eq!(
        service.dispatch(prepared, &id).await.err().unwrap().code,
        ErrorCode::ModelMismatch
    );
}

#[test]
fn thinking_blocks_are_not_output_but_a_second_text_block_is_refused() {
    let text = json!({"type":"text","text":unchanged().to_string()});
    let message = |content: Value| {
        serde_json::to_vec(&json!({"type":"message","role":"assistant","model":MODEL,
            "stop_reason":"end_turn","content":content,"usage":{}}))
        .unwrap()
    };
    assert!(parse_response(
        &message(json!([{"type":"thinking","thinking":"..."}, text.clone()])),
        MODEL,
        false
    )
    .is_ok());
    assert_eq!(
        parse_response(&message(json!([text.clone(), text])), MODEL, false)
            .unwrap_err()
            .code,
        ErrorCode::MalformedResponse
    );
    assert_eq!(
        parse_response(
            &message(json!([{"type":"thinking","thinking":"..."}])),
            MODEL,
            false
        )
        .unwrap_err()
        .code,
        ErrorCode::MalformedResponse
    );
}

#[test]
fn model_list_drops_retired_keeps_deprecated_and_ignores_unsafe_ids() {
    let raw = serde_json::to_vec(&json!({"data":[
        {"id":"claude-haiku-5-5","display_name":"Claude Haiku 5.5","lifecycle":"active"},
        {"id":"claude-old","display_name":"Old","lifecycle":"retired"},
        {"id":"claude-sonnet-4-6","display_name":"Claude Sonnet 4.6","lifecycle":"deprecated"},
        {"id":"x y","display_name":"bad","lifecycle":"active"},
        {"display_name":"no id"}
    ],"has_more":false}))
    .unwrap();
    let (models, next) = parse_model_page(&raw).unwrap();
    assert_eq!(next, None);
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["claude-haiku-5-5", "claude-sonnet-4-6"]
    );
    assert_eq!(models[1].lifecycle, "deprecated");
    assert!(parse_model_page(b"not json").is_err());
}

#[tokio::test]
async fn listing_models_is_one_authenticated_get_and_needs_a_stored_key() {
    let list = json!({"data":[{"id":"claude-haiku-5-5","display_name":"Claude Haiku 5.5","lifecycle":"active"}]});
    let server = server(200, list, Duration::ZERO, false).await;
    let profile = Profile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: PROFILE_REVISION,
        model: None,
        capabilities: None,
    };
    let service = Service::<Anthropic>::create(
        profile,
        Arc::new(MemoryKeys::default()),
        Http::local(server.url.clone(), Duration::from_secs(2)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        service.list_models().await.unwrap_err().code,
        ErrorCode::Disconnected
    );
    assert!(
        server.requests.lock().unwrap().is_empty(),
        "no key stored: nothing may leave the machine"
    );
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    let models = service.list_models().await.unwrap();
    assert_eq!(models[0].id, "claude-haiku-5-5");
    let rows = server.received(1).await;
    assert_eq!(rows.len(), 1);
    let head = rows[0].0.to_ascii_lowercase();
    assert!(
        head.starts_with("get /v1/models?limit=100 http/1.1"),
        "{head}"
    );
    assert!(head.contains("x-api-key: test-key-not-real"));
}

/// The request body names the model the user is connected with: the default, and
/// a model picked later, never a constant; the preview, the bytes that left and
/// the reply check all agree.
#[tokio::test]
async fn the_request_body_names_the_selected_model_not_a_constant() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let (prepared, identity, policy) = prepare_at(&service, 1);
    let preview = prepared.preview();
    assert_eq!(preview.model, MODEL);
    let shown: Value = serde_json::from_str(&preview.exact_json).unwrap();
    assert_eq!(shown["model"], MODEL);
    assert_eq!(shown["output_config"]["effort"], "low");
    assert_eq!(shown["output_config"]["format"]["type"], "json_schema");
    assert_eq!(shown["max_tokens"], OUTPUT_TOKENS);
    let response = service
        .dispatch(prepared, &preview.preview_id)
        .await
        .unwrap();
    response
        .validate(&identity, &policy, &NoCapabilities)
        .unwrap();
    let sent: Value = serde_json::from_slice(&server.received(1).await[0].1).unwrap();
    assert_eq!(sent, shown);
    assert_eq!(sent["model"], MODEL);
}

#[test]
fn effort_and_structured_output_follow_the_reported_capabilities_not_the_model_name() {
    let both = ModelCapabilities {
        image_input: None,
        structured_outputs: Some(true),
        low_effort: Some(true),
    };
    let wire: Value = serde_json::from_slice(
        &body_parts(
            &Shape {
                model: "claude-haiku-4-5".into(),
                capabilities: both,
            },
            "policy",
            "data",
            r#"{"type":"object"}"#,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(wire["model"], "claude-haiku-4-5");
    assert_eq!(wire["output_config"]["effort"], "low");
    assert_eq!(wire["output_config"]["format"]["type"], "json_schema");
    assert_eq!(
        wire["system"], "policy",
        "the schema is enforced, not described"
    );
    for (unknown, effort) in [
        (ModelCapabilities::default(), Some("low")),
        (
            ModelCapabilities {
                image_input: Some(true),
                structured_outputs: Some(false),
                low_effort: Some(false),
            },
            None,
        ),
    ] {
        let wire: Value = serde_json::from_slice(
            &body_parts(
                &Shape {
                    model: "claude-sonnet-5-5".into(),
                    capabilities: unknown,
                },
                "policy",
                "data",
                "{}",
            )
            .unwrap(),
        )
        .unwrap();
        assert!(wire["output_config"].get("format").is_none(), "{unknown:?}");
        assert_eq!(wire["output_config"]["effort"].as_str(), effort);
        // The schema is described after the policy instead of enforced.
        let system = wire["system"].as_str().unwrap();
        assert!(system.starts_with("policy\n") && system.ends_with("{}"));
    }
}

#[test]
fn the_structured_schema_is_wrapped_and_uses_only_keywords_anthropic_accepts() {
    let portable = json!({"$schema":"x","title":"T","oneOf":[{"$ref":"#/definitions/A"}],
        "definitions":{"A":{"type":"object","properties":{"n":{"type":"integer","format":"uint32","minimum":0}},
        "required":["n"],"additionalProperties":false}}});
    let schema = structured_schema(&portable.to_string()).unwrap();
    assert_eq!(
        schema,
        json!({"type":"object","properties":{"result":{"anyOf":[{"$ref":"#/$defs/A"}]}},
            "required":["result"],"additionalProperties":false,
            "$defs":{"A":{"type":"object","properties":{"n":{"type":"integer"}},
            "required":["n"],"additionalProperties":false}}})
    );
}

/// Every name under every `properties` map, at any depth.
fn property_names(schema: &Value, names: &mut Vec<String>) {
    match schema {
        Value::Object(map) => {
            if let Some(Value::Object(properties)) = map.get("properties") {
                names.extend(properties.keys().cloned());
            }
            map.values().for_each(|child| property_names(child, names));
        }
        Value::Array(values) => values.iter().for_each(|child| property_names(child, names)),
        _ => {}
    }
}

#[test]
fn property_and_definition_names_survive_normalizing() {
    let portable = json!({"type":"object","properties":{
        "title":{"type":"string","title":"dropped"},
        "format":{"type":"string"},
        "oneOf":{"$ref":"#/definitions/default"}},
        "definitions":{"default":{"type":"object","properties":{"minimum":{"type":"integer"}}}}});
    let schema = structured_schema(&portable.to_string()).unwrap();
    let result = &schema["properties"]["result"];
    assert_eq!(result["properties"]["title"], json!({"type":"string"}));
    assert_eq!(result["properties"]["format"], json!({"type":"string"}));
    assert_eq!(
        result["properties"]["oneOf"],
        json!({"$ref":"#/$defs/default"})
    );
    assert_eq!(
        schema["$defs"]["default"]["properties"]["minimum"],
        json!({"type":"integer"})
    );
}

#[tokio::test]
async fn the_compiled_result_schema_keeps_every_property_name() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let request = request(setup(&server).connection().unwrap());
    let policy = request.policy.clone();
    let identity = request.identity.clone();
    let (protocol, shape) = default_shape();
    let Compilation::Prepared(compiled) = jargon_compose::compile(
        request,
        &identity,
        &policy,
        &crate::service::TextBudget {
            protocol: &protocol,
            shape: &shape,
        },
    )
    .unwrap() else {
        panic!("expected a compiled rewrite");
    };
    let portable: Value = serde_json::from_str(compiled.portable_result_schema()).unwrap();
    let mut before = Vec::new();
    property_names(&portable, &mut before);
    let mut after = Vec::new();
    property_names(
        &structured_schema(compiled.portable_result_schema()).unwrap(),
        &mut after,
    );
    assert_eq!(after.remove(0), "result");
    before.sort();
    after.sort();
    assert!(!before.is_empty());
    assert_eq!(after, before);
}

#[test]
fn a_structured_reply_is_unwrapped_and_an_unwrapped_one_is_refused() {
    let message = |text: Value| {
        serde_json::to_vec(&json!({"type":"message","role":"assistant","model":MODEL,
            "stop_reason":"end_turn","content":[{"type":"text","text":text.to_string()}],"usage":{}}))
        .unwrap()
    };
    let (result, _, _) =
        parse_response(&message(json!({"result": unchanged()})), MODEL, true).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap()["status"],
        "unchanged"
    );
    assert_eq!(
        parse_response(&message(unchanged()), MODEL, true)
            .unwrap_err()
            .code,
        ErrorCode::MalformedResponse
    );
}

#[tokio::test]
async fn test_connection_sends_one_tiny_request_with_the_selected_model() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let report = service.test_connection().await.unwrap();
    assert!(report.ok, "{report:?}");
    assert_eq!(report.model, MODEL);
    let rows = server.received(1).await;
    assert_eq!(rows.len(), 1);
    let head = rows[0].0.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/messages http/1.1"), "{head}");
    assert!(head.contains("x-api-key: test-key-not-real"));
    let wire: Value = serde_json::from_slice(&rows[0].1).unwrap();
    assert_eq!(wire["model"], MODEL);
    assert_eq!(wire["max_tokens"], 16);
    assert!(!report.message.contains(SECRET));
}

#[tokio::test]
async fn test_connection_follows_a_model_chosen_later_and_reports_failure_verbatim() {
    let missing = json!({"type":"error","error":{"type":"not_found_error","message":"model: claude-sonnet-5-5"}});
    let server = server(404, missing, Duration::ZERO, false).await;
    let service = setup(&server);
    service.set_model("claude-sonnet-5-5").unwrap();
    let report = service.test_connection().await.unwrap();
    assert!(!report.ok);
    assert_eq!(report.model, "claude-sonnet-5-5");
    assert_eq!(report.http_status, Some(404));
    assert!(
        report.message.contains("model: claude-sonnet-5-5"),
        "{}",
        report.message
    );
    let rows = server.received(1).await;
    assert!(rows[0].0.starts_with("GET /v1/models"), "{}", rows[0].0);
    let wire: Value = serde_json::from_slice(&rows.last().unwrap().1).unwrap();
    assert_eq!(wire["model"], "claude-sonnet-5-5");
}

#[tokio::test]
async fn test_connection_needs_a_stored_key_and_sends_nothing_without_one() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = Service::<Anthropic>::create(
        Profile {
            profile_id: uuid::Uuid::new_v4().to_string(),
            revision: PROFILE_REVISION,
            model: None,
            capabilities: None,
        },
        Arc::new(MemoryKeys::default()),
        Http::local(server.url.clone(), Duration::from_secs(1)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        service.test_connection().await.unwrap_err().code,
        ErrorCode::Disconnected
    );
    assert!(server.requests.lock().unwrap().is_empty());
}

#[test]
fn a_saved_key_is_ready_after_a_relaunch_without_being_read() {
    let keychain = Arc::new(SavedKeys::holding(SECRET));
    let profile = Profile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: PROFILE_REVISION,
        model: None,
        capabilities: None,
    };
    let service = Service::<Anthropic>::create(
        profile,
        keychain.clone(),
        Http::local(
            "http://127.0.0.1:9/v1/messages".into(),
            Duration::from_secs(1),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(!service.snapshot().unwrap().credential_stored);
    assert!(service.sync_credential_presence().unwrap());
    assert!(service.snapshot().unwrap().credential_stored);
    assert_eq!(keychain.loads.load(std::sync::atomic::Ordering::SeqCst), 0);
    // The explicit "Use saved key" action also checks presence only.
    service.restore_key().unwrap();
    assert!(service.snapshot().unwrap().credential_stored);
    assert_eq!(keychain.loads.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[tokio::test]
async fn key_down_prewarm_opens_one_connection_that_the_real_request_reuses() {
    use std::sync::atomic::Ordering;
    let server = keep_alive("/v1/messages").await;
    let (accepted, methods) = (&server.accepted, &server.methods);
    let http = Http::local(server.url.clone(), Duration::from_secs(5)).unwrap();
    http.prewarm().await;
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    assert_eq!(*methods.lock().unwrap(), ["HEAD"]);
    http.prewarm().await;
    assert_eq!(
        methods.lock().unwrap().len(),
        1,
        "recent traffic needs no second warm-up"
    );
    let body = http
        .send(
            &Service::<Anthropic>::protocol(),
            Zeroizing::new(b"{}".to_vec()),
            &ApiKey::new(SECRET.into()).unwrap(),
            &CancellationToken::new(),
            &CancellationToken::new(),
            Instant::now() + Duration::from_secs(5),
        )
        .await
        .unwrap();
    assert_eq!(body, b"{}");
    assert_eq!(*methods.lock().unwrap(), ["HEAD", "POST"]);
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        1,
        "the real request reused the warm connection"
    );
}

/// A model picked from the account list keeps what the list reported for it across a relaunch,
/// from the saved profile alone: nothing is fetched to know it.
#[tokio::test]
async fn a_saved_pick_keeps_its_reported_capabilities_without_asking_again() {
    const CHOSEN: &str = "claude-sonnet-5-5";
    let server = server(200, json!({}), Duration::ZERO, false).await;
    let reported = ModelCapabilities {
        image_input: Some(true),
        structured_outputs: Some(true),
        low_effort: Some(true),
    };
    let saved: Profile = serde_json::from_value(json!({
        "profileId": uuid::Uuid::new_v4().to_string(), "revision": 1, "model": CHOSEN,
        "capabilities": {"imageInput": true, "structuredOutputs": true, "lowEffort": true}
    }))
    .unwrap();
    assert_eq!(saved.capabilities, Some(reported));
    let service = Service::<Anthropic>::create(
        saved,
        Arc::new(MemoryKeys::default()),
        Http::local(server.url.clone(), Duration::from_secs(1)).unwrap(),
    )
    .unwrap();
    assert_eq!(service.image_input(), Some(true));
    assert_eq!(service.capabilities().unwrap(), reported);
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    service
        .grant_consent(grant_for(&service, 1, CHOSEN))
        .unwrap();
    let (prepared, _, _) = prepare_at(&service, 1);
    let shown: Value = serde_json::from_str(&prepared.preview().exact_json).unwrap();
    assert_eq!(shown["output_config"]["effort"], "low");
    assert_eq!(shown["output_config"]["format"]["type"], "json_schema");
    assert!(server.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn each_anthropic_failure_has_its_own_code() {
    let error = |kind: &str| json!({"type":"error","error":{"type":kind,"message":"m"}});
    for (status, body, expected) in [
        (
            400,
            error("invalid_request_error"),
            ErrorCode::InvalidRequest,
        ),
        (413, error("request_too_large"), ErrorCode::InputTooLarge),
        (400, error("billing_error"), ErrorCode::QuotaExhausted),
        (402, error("billing_error"), ErrorCode::QuotaExhausted),
        (429, error("rate_limit_error"), ErrorCode::RateLimited),
        (529, error("overloaded_error"), ErrorCode::Overloaded),
        (500, error("api_error"), ErrorCode::ProviderUnavailable),
        (
            401,
            error("authentication_error"),
            ErrorCode::Authentication,
        ),
        (404, error("not_found_error"), ErrorCode::UnavailableModel),
    ] {
        let server = server(status, body, Duration::ZERO, false).await;
        let service = setup(&server);
        let (prepared, _, _) = prepare(&service);
        let id = prepared.preview().preview_id;
        let failure = service.dispatch(prepared, &id).await.err().unwrap();
        assert_eq!(failure.code, expected, "{status}");
        assert!(failure.request_may_have_been_received);
    }
}

#[tokio::test]
async fn the_model_list_follows_has_more_to_the_last_page() {
    let server = serve_with("/v1/messages", Duration::ZERO, "", |head| {
        let page = if head.contains("after_id=claude-one") {
            json!({"data":[{"id":"claude-two","display_name":"Two","lifecycle":"active"}],
                "has_more":false,"first_id":"claude-two","last_id":"claude-two"})
        } else {
            json!({"data":[{"id":"claude-one","display_name":"One","lifecycle":"active"}],
                "has_more":true,"first_id":"claude-one","last_id":"claude-one"})
        };
        (200, page)
    })
    .await;
    let service = Service::<Anthropic>::create(
        Profile {
            profile_id: uuid::Uuid::new_v4().to_string(),
            revision: PROFILE_REVISION,
            model: None,
            capabilities: None,
        },
        Arc::new(MemoryKeys::default()),
        Http::local(server.url.clone(), Duration::from_secs(2)).unwrap(),
    )
    .unwrap();
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    let models = service.list_models().await.unwrap();
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["claude-one", "claude-two"]
    );
    let paths: Vec<String> = server
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(head, _)| head.split(' ').nth(1).unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        paths,
        [
            "/v1/models?limit=100",
            "/v1/models?limit=100&after_id=claude-one"
        ]
    );
}

#[tokio::test]
async fn the_key_is_read_from_the_keychain_once_per_credential_change() {
    use std::sync::atomic::Ordering;
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let keychain = Arc::new(SavedKeys::holding(SECRET));
    let service = Service::<Anthropic>::create(
        Profile {
            profile_id: uuid::Uuid::new_v4().to_string(),
            revision: PROFILE_REVISION,
            model: None,
            capabilities: None,
        },
        keychain.clone(),
        Http::local(server.url.clone(), Duration::from_secs(1)).unwrap(),
    )
    .unwrap();
    service.restore_key().unwrap();
    service.test_connection().await.unwrap();
    service.test_connection().await.unwrap();
    assert_eq!(keychain.loads.load(Ordering::SeqCst), 1);
    service.restore_key().unwrap();
    service.test_connection().await.unwrap();
    assert_eq!(
        keychain.loads.load(Ordering::SeqCst),
        2,
        "a credential change drops the copy"
    );
    service
        .set_key(ApiKey::new("another-test-key".into()).unwrap())
        .unwrap();
    service.test_connection().await.unwrap();
    assert_eq!(
        keychain.loads.load(Ordering::SeqCst),
        2,
        "the key just set is the one in use"
    );
    let rows = server.received(1).await;
    assert!(rows
        .last()
        .unwrap()
        .0
        .to_ascii_lowercase()
        .contains("x-api-key: another-test-key"));
}

#[tokio::test]
async fn the_production_client_refuses_plain_http() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let http = Http::new(server.url.clone(), Duration::from_secs(1)).unwrap();
    let error = http
        .send(
            &Service::<Anthropic>::protocol(),
            Zeroizing::new(b"{}".to_vec()),
            &ApiKey::new(SECRET.into()).unwrap(),
            &CancellationToken::new(),
            &CancellationToken::new(),
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::ConnectionLost);
    assert!(server.requests.lock().unwrap().is_empty());
}

/// A pick saved before capabilities were recorded learns them the first time the user sends
/// something, from one model-list request, and never asks again.
const CHOSEN: &str = "claude-sonnet-5-5";
/// Loopback Anthropic that lists one picked model with its capabilities and answers messages.
/// The account's model list offering the picked model with every capability.
fn picked_listed() -> (u16, Value) {
    (
        200,
        json!({"data":[{"id":CHOSEN,"display_name":"Sonnet","lifecycle":"active",
            "capabilities":{"image_input":{"supported":true},
            "structured_outputs":{"supported":true},
            "effort":{"supported":true,"low":{"supported":true}}}}],"has_more":false}),
    )
}
fn picked_reply() -> (u16, Value) {
    (
        200,
        json!({"id":"msg_mock","type":"message","role":"assistant","model":CHOSEN,
            "stop_reason":"end_turn","content":[{"type":"text","text":"OK"}],
            "usage":{"input_tokens":1,"output_tokens":1}}),
    )
}
async fn picked_model_server() -> Server {
    answering_server(picked_listed(), picked_reply()).await
}
/// Loopback Anthropic that answers the model list and messages with fixed replies.
async fn answering_server(models: (u16, Value), messages: (u16, Value)) -> Server {
    serve_with("/v1/messages", Duration::ZERO, "", move |head| {
        if head.starts_with("GET /v1/models") {
            models.clone()
        } else {
            messages.clone()
        }
    })
    .await
}
fn picked_model_service(url: String) -> Service<Anthropic> {
    let saved: Profile = serde_json::from_value(json!({
        "profileId": uuid::Uuid::new_v4().to_string(), "revision": 1, "model": CHOSEN
    }))
    .unwrap();
    Service::<Anthropic>::create(
        saved,
        Arc::new(MemoryKeys::default()),
        Http::local(url, Duration::from_secs(2)).unwrap(),
    )
    .unwrap()
}
#[tokio::test]
async fn a_pick_saved_without_capabilities_learns_them_once_when_the_user_tests() {
    let server = picked_model_server().await;
    let (url, seen) = (server.url.clone(), server.requests.clone());
    let service = picked_model_service(url);
    assert_eq!(service.image_input(), None);
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing is asked before the user acts"
    );
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    service.test_connection().await.unwrap();
    service.test_connection().await.unwrap();
    let rows = seen.lock().unwrap().clone();
    let heads: Vec<String> = rows
        .iter()
        .map(|(head, _)| head.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        heads,
        [
            "GET /v1/models?limit=100",
            "POST /v1/messages",
            "POST /v1/messages"
        ]
    );
    let probe: Value = serde_json::from_slice(&rows[1].1).unwrap();
    assert_eq!(probe["output_config"]["effort"], "low");
    assert_eq!(service.image_input(), Some(true));
}

#[tokio::test]
async fn a_pick_saved_without_capabilities_learns_them_once_before_a_rewrite() {
    let server = picked_model_server().await;
    let (url, seen) = (server.url.clone(), server.requests.clone());
    let service = picked_model_service(url);
    let learned = Arc::new(Mutex::new(Vec::new()));
    let recorder = learned.clone();
    service
        .on_capabilities_learned(move |model, capabilities| {
            recorder
                .lock()
                .unwrap()
                .push((model.to_owned(), capabilities))
        })
        .unwrap();
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    service
        .grant_consent(grant_for(&service, 1, CHOSEN))
        .unwrap();
    let rewrite = request(service.connection().unwrap());
    let mut dictated = rewrite.clone();
    dictated.controls.mode = jargon_compose::Mode::Dictate;
    service.learn_capabilities_for(&dictated).await.unwrap();
    service.revoke_consent().unwrap();
    service.learn_capabilities_for(&rewrite).await.unwrap();
    assert!(
        seen.lock().unwrap().is_empty(),
        "neither dictation nor a rewrite without consent asks Anthropic"
    );
    service
        .grant_consent(grant_for(&service, 2, CHOSEN))
        .unwrap();
    for _ in 0..2 {
        service.learn_capabilities_for(&rewrite).await.unwrap();
        let (prepared, _, _) = prepare_at(&service, 2);
        let shown: Value = serde_json::from_str(&prepared.preview().exact_json).unwrap();
        assert_eq!(shown["model"], CHOSEN);
        assert_eq!(shown["output_config"]["effort"], "low");
        assert_eq!(shown["output_config"]["format"]["type"], "json_schema");
    }
    let heads: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(head, _)| head.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(heads, ["GET /v1/models?limit=100"]);
    assert_eq!(
        *learned.lock().unwrap(),
        [(
            CHOSEN.to_owned(),
            ModelCapabilities {
                image_input: Some(true),
                structured_outputs: Some(true),
                low_effort: Some(true),
            }
        )]
    );
}

/// A connected picked model with consent, ready for a rewrite.
fn consented_pick(url: String) -> (Service<Anthropic>, ComposeRequestV1) {
    let service = picked_model_service(url);
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    service
        .grant_consent(grant_for(&service, 1, CHOSEN))
        .unwrap();
    let rewrite = request(service.connection().unwrap());
    (service, rewrite)
}
fn heads(seen: &Mutex<Vec<(String, Vec<u8>)>>) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|(head, _)| head.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

#[tokio::test]
async fn a_failed_or_unhelpful_lookup_is_tried_once_per_credential_and_never_saved() {
    for models in [
        (
            500,
            json!({"type":"error","error":{"type":"api_error","message":"m"}}),
        ),
        // A first page without the pick, with more to come: one page is all a lookup reads.
        (
            200,
            json!({"data":[{"id":"claude-other","display_name":"Other"}],
                "has_more":true,"last_id":"claude-other"}),
        ),
    ] {
        let server = answering_server(models, picked_reply()).await;
        let (url, seen) = (server.url.clone(), server.requests.clone());
        let (service, rewrite) = consented_pick(url);
        let learned = Arc::new(Mutex::new(0));
        let counter = learned.clone();
        service
            .on_capabilities_learned(move |_, _| *counter.lock().unwrap() += 1)
            .unwrap();
        service.learn_capabilities_for(&rewrite).await.unwrap();
        service.learn_capabilities_for(&rewrite).await.unwrap();
        assert_eq!(heads(&seen), ["GET /v1/models?limit=100"]);
        assert_eq!(
            service.capabilities().unwrap(),
            ModelCapabilities::default()
        );
        assert_eq!(*learned.lock().unwrap(), 0);
        // A new key is a new credential: the lookup may run again.
        service
            .set_key(ApiKey::new(SECRET.into()).unwrap())
            .unwrap();
        service
            .grant_consent(grant_for(&service, 2, CHOSEN))
            .unwrap();
        service.learn_capabilities_for(&rewrite).await.unwrap();
        assert_eq!(heads(&seen).len(), 2);
    }
}

#[tokio::test]
async fn an_unknown_model_is_asked_for_low_effort_until_it_refuses_it() {
    let refused = (
        400,
        json!({"type":"error","error":{"type":"invalid_request_error","message":"m"}}),
    );
    let server = answering_server((500, json!({})), refused).await;
    let (url, seen) = (server.url.clone(), server.requests.clone());
    let (service, _) = consented_pick(url);
    let (prepared, _, _) = prepare_at(&service, 1);
    let shown: Value = serde_json::from_str(&prepared.preview().exact_json).unwrap();
    assert_eq!(shown["output_config"]["effort"], "low");
    let id = prepared.preview().preview_id;
    let error = service.dispatch(prepared, &id).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::InvalidRequest);
    assert_eq!(heads(&seen), ["POST /v1/messages"], "never resent");
    assert_eq!(service.capabilities().unwrap().low_effort, Some(false));
    let (prepared, _, _) = prepare_at(&service, 1);
    let shown: Value = serde_json::from_str(&prepared.preview().exact_json).unwrap();
    assert!(shown.get("output_config").is_none());
}

#[tokio::test]
async fn a_list_longer_than_the_page_cap_fails_before_anything_is_charged() {
    let endless = (
        200,
        json!({"data":[{"id":"claude-other","display_name":"Other"}],
            "has_more":true,"last_id":"claude-other"}),
    );
    let server = answering_server(endless, picked_reply()).await;
    let (url, seen) = (server.url.clone(), server.requests.clone());
    let (service, _) = consented_pick(url);
    let error = service.list_models().await.unwrap_err();
    assert_eq!(error.code, ErrorCode::ResponseTooLarge);
    assert!(!error.usage_may_have_been_charged);
    let heads = heads(&seen);
    assert_eq!(heads.len(), MAX_LIST_PAGES);
    assert_eq!(heads[1], "GET /v1/models?limit=100&after_id=claude-other");
}

#[tokio::test]
async fn a_privacy_purge_drops_the_key_held_in_memory() {
    let server = picked_model_server().await;
    let (url, _seen) = (server.url.clone(), server.requests.clone());
    let (service, _) = consented_pick(url);
    service.list_models().await.unwrap();
    assert!(lock(&service.inner.state).unwrap().key.is_some());
    service.revoke_consent().unwrap();
    assert!(lock(&service.inner.state).unwrap().key.is_none());
}

#[tokio::test]
async fn the_default_model_never_asks_for_the_list_before_a_request() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    service.ensure_capabilities().await.unwrap();
    assert!(server.requests.lock().unwrap().is_empty());
}
