//! The exact requests each route puts on the wire, head and body, against recorded copies.
//! A change here is a change to what reaches the provider.
use super::*;
use jargon_sync::CancellationToken;
use std::time::Instant;
use zeroize::Zeroizing;

/// The request head with the loopback port removed, a blank line, then the body.
pub(super) fn wire(row: &(String, Vec<u8>)) -> String {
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
pub(super) fn assert_golden(name: &str, actual: &str) {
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
fn png() -> Vec<u8> {
    let mut bytes = vec![];
    {
        let mut encoder = png::Encoder::new(&mut bytes, 4, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[127; 4 * 2 * 4]).unwrap();
    }
    bytes
}
async fn text_request(service: &Service<OpenAi>, server: &Server) -> String {
    let request = fixed(fixture::request(
        service.connection().unwrap(),
        "Keep the bottom bar visible.".into(),
    ));
    let (identity, policy) = (request.identity.clone(), request.policy.clone());
    let Preparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .unwrap()
    else {
        panic!("expected a request")
    };
    let id = prepared.preview().preview_id;
    let _ = service.dispatch(*prepared, &id).await;
    wire(&server.requests.lock().unwrap()[0])
}
async fn image_request(route: &str, service: &Service<OpenAi>, server: &Server) -> String {
    let mut grant = service.snapshot().unwrap().consent.unwrap();
    grant.revision += 1;
    grant.classes.insert(DataClass::Image);
    service.grant_consent(grant).unwrap();
    let bytes = png();
    let mut text = fixed(fixture::request(
        service.connection().unwrap(),
        "Describe the synthetic UI.".into(),
    ));
    text.identity.schema_version = 2;
    text.policy.consent_revision = 2;
    let request = ComposeRequestV2 {
        text,
        image_evidence: Some(ImageEvidenceV2 {
            image_id: "00000000-0000-4000-8000-000000000002".into(),
            mime: "image/png".into(),
            width: 4,
            height: 2,
            byte_count: bytes.len() as u32,
            preprocessing_revision: IMAGE_PREPROCESSING_REVISION.into(),
            capability_profile_id: "fixture-native-vision".into(),
            capability_profile_revision: 1,
            consent_revision: 2,
        }),
        capability_profile_revision: 1,
        image_reply: None,
    };
    let (identity, policy) = (request.text.identity.clone(), request.text.policy.clone());
    let Preparation::Prepared(prepared) = service
        .prepare_image(
            request,
            Zeroizing::new(bytes),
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
    assert_golden(&format!("{route}_image_preview.json"), &preview.exact_json);
    let _ = service.dispatch(*prepared, &preview.preview_id).await;
    wire(&server.requests.lock().unwrap()[0])
}
#[tokio::test]
async fn openai_requests_match_the_recorded_wire() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    assert_golden("openai_text.http", &text_request(&service, &server).await);
    let server = super::server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    assert_golden(
        "openai_image.http",
        &image_request("openai", &service, &server).await,
    );
    let server = super::server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    service.test_connection().await.unwrap();
    assert_golden(
        "openai_connection_test.http",
        &wire(&server.requests.lock().unwrap()[0]),
    );
}
#[tokio::test]
async fn openrouter_requests_match_the_recorded_wire() {
    let server = server(200, router_response(unchanged()), Duration::ZERO, false).await;
    let service = setup_router(&server);
    assert_golden(
        "openrouter_text.http",
        &text_request(&service, &server).await,
    );
    let server = super::server(200, router_response(unchanged()), Duration::ZERO, false).await;
    let service = setup_router(&server);
    assert_golden(
        "openrouter_image.http",
        &image_request("openrouter", &service, &server).await,
    );
    let server = super::server(200, router_response(unchanged()), Duration::ZERO, false).await;
    let service = setup_router(&server);
    service.test_connection().await.unwrap();
    assert_golden(
        "openrouter_connection_test.http",
        &wire(&server.requests.lock().unwrap()[0]),
    );
}
#[test]
fn snapshots_and_errors_serialize_as_recorded() {
    for (route, protocol) in [
        ("openai", crate::native_protocol::OpenAi::Direct),
        ("openrouter", crate::native_protocol::OpenAi::OpenRouter),
    ] {
        let profile = Profile {
            profile_id: "00000000-0000-4000-8000-000000000003".into(),
            revision: 1,
        };
        let service = Service::<OpenAi>::create_with_protocol(
            profile.clone(),
            Arc::new(MemoryKeys::default()),
            Http::local(
                "http://127.0.0.1:9/v1/responses".into(),
                Duration::from_secs(1),
            )
            .unwrap(),
            protocol,
        )
        .unwrap();
        service
            .set_key(ApiKey::new(SECRET.into()).unwrap())
            .unwrap();
        let mut consent = grant(&profile);
        consent.origin = protocol.origin().into();
        consent.model = protocol.model(&()).into();
        service.grant_consent(consent).unwrap();
        assert_golden(
            &format!("{route}_snapshot.json"),
            &serde_json::to_string(&service.snapshot().unwrap()).unwrap(),
        );
    }
    assert_golden(
        "error.json",
        &format!(
            "{}\n{}",
            serde_json::to_string(&Error::after(ErrorCode::Overloaded)).unwrap(),
            Error::before(ErrorCode::Disconnected)
        ),
    );
}
