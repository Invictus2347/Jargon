//! Runs against a real Ollama or LM Studio on this Mac. It depends on a model
//! that happens to be loaded and on how busy the machine is, so it is ignored
//! by default and run on request. With neither server offering a chat model it
//! passes after printing why. It never downloads a model, starts a server or
//! sends text anywhere but loopback. Set `JARGON_LOCAL_MODEL` to pick a model
//! other than the first listed.
//!
//!     cargo test -p jargon-local-endpoint --test real_server -- --ignored --nocapture
use jargon_compose::*;
use jargon_local_endpoint::*;

fn request(connection: Connection) -> ComposeRequestV1 {
    let source = RuleRef {
        source: RuleSource::Neutral,
        id: "fixture-default".into(),
        revision: 1,
    };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "real-server-integration".into(),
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
            text: "Please keep the bottm bar visible.".into(),
            intent: Intent::FluentWriting,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
            clarification: None,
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

#[tokio::test]
#[ignore = "needs a local model server; run with --ignored"]
async fn a_real_local_server_connects_warms_tests_and_rewrites() {
    let service = LocalEndpointService::new().unwrap();
    let mut chosen = None;
    for runtime in Runtime::ALL {
        let Ok(info) = service
            .inspect(runtime.default_origin(), CancellationToken::new())
            .await
        else {
            println!(
                "{}: no server answered on {}",
                runtime.name(),
                runtime.default_origin()
            );
            continue;
        };
        println!(
            "{}: running, {} chat model(s): {:?}",
            runtime.name(),
            info.models.len(),
            info.models
        );
        let wanted = std::env::var("JARGON_LOCAL_MODEL").ok();
        let model = info
            .models
            .iter()
            .find(|m| wanted.as_deref().is_none_or(|w| w == m.id))
            .map(|m| m.id.clone());
        if let Some(model) = model {
            chosen = Some((runtime, model));
            break;
        }
    }
    let Some((runtime, model)) = chosen else {
        println!(
            "SKIPPED: no real local server with a chat model. To run this, pull one yourself, \
             for example `{}`.",
            Runtime::Ollama.pull_command()
        );
        return;
    };
    let profile = ConnectionProfile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
        origin: runtime.default_origin().into(),
        model: model.clone(),
        output_tokens: 768,
        route_consent_reference: "real-server-integration".into(),
        protocol: Protocol::OpenAi,
    };
    service
        .connect(profile, CancellationToken::new())
        .await
        .expect("connect");

    let warm = service.warm_up(CancellationToken::new()).await;
    println!("warm-up: {warm:?}");
    assert!(warm.is_ok());

    let test = service.test_connection(CancellationToken::new()).await;
    println!("test connection: {test:?}");
    assert!(test.ok, "{}", test.message);

    // A rewrite must reach the model and come back through the strict validator
    // with text to insert.
    let request = request(service.connection().unwrap());
    let (identity, policy) = (request.identity.clone(), request.policy.clone());
    let started = std::time::Instant::now();
    let LocalPreparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await
        .expect("prepare")
    else {
        panic!("unexpected bypass");
    };
    let response = service.dispatch(*prepared).await.expect("dispatch");
    // The request is the fixed sentence above, so its reply is safe to print.
    let reply = response.unvalidated_json().to_owned();
    let verdict = response
        .validate(&identity, &policy, &NoCapabilities)
        .map(|v| v.final_text);
    println!(
        "rewrite in {} ms: {verdict:?}",
        started.elapsed().as_millis()
    );
    assert!(
        matches!(verdict, Ok(Some(_))),
        "the model's reply did not pass validation: {reply}"
    );
}
