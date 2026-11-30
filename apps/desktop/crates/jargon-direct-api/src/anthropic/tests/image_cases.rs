//! A screenshot reaches the Anthropic request body, and only when the model and the
//! consent allow it.
use super::*;
use jargon_sync::CancellationToken;

/// A structurally valid stripped PNG (signature, IHDR, IDAT, IEND), pixels irrelevant here.
pub(super) fn png(width: u32, height: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0, 0, 0, 0]);
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    chunk(&mut out, b"IEND", &[]);
    out
}
fn evidence(png: &[u8], consent_revision: u32) -> ImageEvidenceV2 {
    ImageEvidenceV2 {
        image_id: uuid::Uuid::new_v4().to_string(),
        mime: "image/png".into(),
        width: 64,
        height: 48,
        byte_count: png.len() as u32,
        preprocessing_revision: IMAGE_PREPROCESSING_REVISION.into(),
        capability_profile_id: "native-anthropic-api".into(),
        capability_profile_revision: 1,
        consent_revision,
    }
}
pub(super) fn v2(
    service: &Service<Anthropic>,
    png: &[u8],
    consent_revision: u32,
) -> ComposeRequestV2 {
    let mut text = request(service.connection().unwrap());
    text.identity.schema_version = 2;
    ComposeRequestV2 {
        text,
        image_evidence: Some(evidence(png, consent_revision)),
        capability_profile_revision: 1,
        image_reply: None,
    }
}
fn with_image_consent(service: &Service<Anthropic>, revision: u32) {
    let mut grant = grant_for(service, revision, &service.model().unwrap());
    grant.classes.insert(DataClass::Image);
    service.grant_consent(grant).unwrap();
}
fn prepare_image(
    service: &Service<Anthropic>,
    request: ComposeRequestV2,
    png: Vec<u8>,
    consent_revision: u32,
) -> Result<Preparation<Anthropic>> {
    let mut request = request;
    request.text.policy.consent_revision = consent_revision;
    let identity = request.text.identity.clone();
    let policy = request.text.policy.clone();
    service.prepare_image(
        request,
        Zeroizing::new(png),
        &identity,
        &policy,
        CancellationToken::new(),
        Instant::now() + Duration::from_secs(30),
    )
}

fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[tokio::test]
async fn the_screenshot_is_in_the_request_body_the_provider_receives() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    with_image_consent(&service, 2);
    let image = png(64, 48);
    let request = v2(&service, &image, 2);
    let Preparation::Prepared(prepared) = prepare_image(&service, request, image.clone(), 2)
        .unwrap_or_else(|_| panic!("the default model takes images"))
    else {
        panic!("expected an image rewrite");
    };
    let preview = prepared.preview();
    // The review shows metadata, never the pixels.
    assert!(preview.metadata_only);
    assert_eq!(preview.image_metadata.as_ref().unwrap().width, 64);
    assert!(preview.included_classes.contains(&DataClass::Image));
    assert!(!preview.exact_json.contains(&base64_encode(&image)));
    let id = preview.preview_id.clone();
    service.dispatch(*prepared, &id).await.unwrap();
    let rows = server.received(1).await;
    assert_eq!(rows.len(), 1);
    let wire: Value = serde_json::from_slice(&rows[0].1).unwrap();
    assert_eq!(wire["model"], MODEL);
    let content = wire["messages"][0]["content"].as_array().unwrap();
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["source"]["type"], "base64");
    assert_eq!(content[0]["source"]["media_type"], "image/png");
    assert_eq!(content[0]["source"]["data"], base64_encode(&image));
    assert_eq!(content[1]["type"], "text");
    assert!(content[1]["text"]
        .as_str()
        .unwrap()
        .contains("image_evidence"));
}

#[tokio::test]
async fn an_unknown_or_text_only_model_never_sends_an_image() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    // Another model, unknown to the Models API list: treated as text-only.
    service.set_model("claude-sonnet-5-5").unwrap();
    with_image_consent(&service, 2);
    let image = png(64, 48);
    let request = v2(&service, &image, 2);
    let error = prepare_image(&service, request, image, 2).err().unwrap();
    assert_eq!(error.code, ErrorCode::UnsupportedModality);
    assert!(server.requests.lock().unwrap().is_empty());
    assert_eq!(service.image_input(), None);
}

#[tokio::test]
async fn the_account_model_list_decides_image_input_for_the_selected_model() {
    let list = json!({"data":[
        {"id":"claude-haiku-5-5","display_name":"Haiku","lifecycle":"active","capabilities":{"image_input":{"supported":true}}},
        {"id":"claude-text-only","display_name":"Text","lifecycle":"active","capabilities":{"image_input":{"supported":false}}},
        {"id":"claude-silent","display_name":"Silent","lifecycle":"active"}
    ]});
    let server = server(200, list, Duration::ZERO, false).await;
    let service = setup(&server);
    let models = service.list_models().await.unwrap();
    assert_eq!(models[0].capabilities.image_input, Some(true));
    assert_eq!(models[1].capabilities.image_input, Some(false));
    assert_eq!(models[2].capabilities.image_input, None);
    for (model, expected) in [
        ("claude-haiku-5-5", Some(true)),
        ("claude-text-only", Some(false)),
        ("claude-silent", None),
        (MODEL, Some(true)),
    ] {
        service.set_model(model).unwrap();
        assert_eq!(service.image_input(), expected, "{model}");
    }
}

#[tokio::test]
async fn the_screenshot_needs_its_own_consent_class() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    // Text consent only: no Image class.
    let service = setup(&server);
    let image = png(64, 48);
    let request = v2(&service, &image, 1);
    let error = prepare_image(&service, request, image, 1).err().unwrap();
    assert_eq!(error.code, ErrorCode::ConsentRequired);
    assert!(server.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn pixels_that_do_not_match_the_typed_metadata_are_refused() {
    let server = server(200, reply(unchanged()), Duration::ZERO, false).await;
    let service = setup(&server);
    with_image_consent(&service, 2);
    let image = png(64, 48);
    let mut wrong_size = v2(&service, &image, 2);
    wrong_size.image_evidence.as_mut().unwrap().width = 65;
    let mut wrong_count = v2(&service, &image, 2);
    wrong_count.image_evidence.as_mut().unwrap().byte_count += 1;
    let mut trailing = image.clone();
    trailing.extend_from_slice(b"EXIF");
    let mut extra_chunk = image.clone();
    extra_chunk.splice(33..33, [0, 0, 0, 0, b't', b'E', b'X', b't', 0, 0, 0, 0]);
    let garbage = b"not a png at all".to_vec();
    for (request, bytes) in [
        (wrong_size, image.clone()),
        (wrong_count, image.clone()),
        (v2(&service, &trailing, 2), trailing),
        (v2(&service, &extra_chunk, 2), extra_chunk),
        (v2(&service, &garbage, 2), garbage),
    ] {
        let error = prepare_image(&service, request, bytes, 2).err().unwrap();
        assert_eq!(error.code, ErrorCode::UnsupportedModality);
    }
    assert!(server.requests.lock().unwrap().is_empty());
}

#[test]
fn image_tokens_follow_the_documented_estimate() {
    // width * height / 750, rounded up, plus slack; the native bound is 2048 px and 2 MP.
    assert_eq!(image_token_upper_bound(1500, 1000), Some(2000 + 64));
    assert_eq!(image_token_upper_bound(0, 10), None);
    assert_eq!(image_token_upper_bound(2049, 10), None);
    assert_eq!(image_token_upper_bound(2048, 1000), None);
}
