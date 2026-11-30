//! The exact requests the Anthropic route puts on the wire, head and body, against recorded
//! copies. A change here is a change to what reaches Anthropic.
use super::*;
use jargon_sync::CancellationToken;

fn wire(row: &(String, Vec<u8>)) -> String {
    let head: Vec<&str> = row
        .0
        .lines()
        .map(|line| {
            if line.to_ascii_lowercase().starts_with("host:") {
                "host: loopback"
            } else {
                line
            }
        })
        .collect();
    format!("{}\n\n{}", head.join("\n"), String::from_utf8_lossy(&row.1))
}
fn assert_golden(name: &str, actual: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/tests/golden")
        .join(name);
    let expected = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        actual == expected,
        "{name} differs from the recorded request:\n{actual}"
    );
}
fn fixed(mut request: ComposeRequestV1) -> ComposeRequestV1 {
    request.identity.attempt_id = "00000000-0000-4000-8000-000000000001".into();
    request
}
async fn text_request(service: &Service<Anthropic>, server: &Server) -> String {
    let mut request = fixed(request(service.connection().unwrap()));
    request.policy.consent_revision = service.snapshot().unwrap().consent_revision;
    let (identity, policy) = (request.identity.clone(), request.policy.clone());
    let Preparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .unwrap()
    else {
        panic!("expected a request")
    };
    let id = prepared.preview().preview_id;
    let _ = service.dispatch(*prepared, &id).await;
    wire(&server.received(1).await[0])
}
#[tokio::test]
async fn anthropic_requests_match_the_recorded_wire() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    assert_golden(
        "anthropic_text.http",
        &text_request(&service, &server).await,
    );

    // A model nothing has reported on: no structured output and no effort setting.
    let server = super::server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    service.set_model("claude-unlisted-1").unwrap();
    service
        .grant_consent(grant_for(&service, 2, "claude-unlisted-1"))
        .unwrap();
    assert_golden(
        "anthropic_text_unreported_model.http",
        &text_request(&service, &server).await,
    );

    let server = super::server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    let mut grant = grant_for(&service, 2, MODEL);
    grant.classes.insert(DataClass::Image);
    service.grant_consent(grant).unwrap();
    let png = image_cases::png(64, 48);
    let mut request = image_cases::v2(&service, &png, 2);
    request.text = fixed(request.text);
    request.text.policy.consent_revision = 2;
    request.image_evidence.as_mut().unwrap().image_id =
        "00000000-0000-4000-8000-000000000002".into();
    let (identity, policy) = (request.text.identity.clone(), request.text.policy.clone());
    let Preparation::Prepared(prepared) = service
        .prepare_image(
            request,
            Zeroizing::new(png),
            &identity,
            &policy,
            CancellationToken::new(),
            Instant::now() + Duration::from_secs(30),
        )
        .unwrap()
    else {
        panic!("expected a request")
    };
    let preview = prepared.preview();
    assert_golden("anthropic_image_preview.json", &preview.exact_json);
    let _ = service.dispatch(*prepared, &preview.preview_id).await;
    assert_golden("anthropic_image.http", &wire(&server.received(1).await[0]));

    let server = super::server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    service.test_connection().await.unwrap();
    assert_golden(
        "anthropic_connection_test.http",
        &wire(&server.received(1).await[0]),
    );

    let page = json!({"data":[{"id":MODEL,"display_name":"Haiku","lifecycle":"active"}],
        "has_more":true,"last_id":"claude-next"});
    let server = super::server(200, page, Duration::ZERO, false).await;
    let service = setup(&server);
    let _ = service.read_models(2, Duration::from_secs(1)).await;
    let rows = server.received(2).await;
    assert_golden("anthropic_models_first_page.http", &wire(&rows[0]));
    assert_golden("anthropic_models_next_page.http", &wire(&rows[1]));
}
#[test]
fn snapshot_and_error_serialize_as_recorded() {
    let service = Service::<Anthropic>::create(
        Profile {
            profile_id: "00000000-0000-4000-8000-000000000003".into(),
            revision: PROFILE_REVISION,
            model: None,
            capabilities: None,
        },
        Arc::new(MemoryKeys::default()),
        Http::local(
            "http://127.0.0.1:9/v1/messages".into(),
            Duration::from_secs(1),
        )
        .unwrap(),
    )
    .unwrap();
    service
        .set_key(ApiKey::new(SECRET.into()).unwrap())
        .unwrap();
    service
        .grant_consent(grant_for(&service, 1, MODEL))
        .unwrap();
    assert_golden(
        "anthropic_snapshot.json",
        &serde_json::to_string(&service.snapshot().unwrap()).unwrap(),
    );
    assert_golden(
        "anthropic_error.json",
        &serde_json::to_string(&Error::after(ErrorCode::Overloaded)).unwrap(),
    );
}
