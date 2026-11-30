use super::*;
use jargon_sync::CancellationToken;
use std::time::Instant;
use zeroize::Zeroizing;
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![];
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![127; (width * height * 4) as usize])
            .unwrap();
    }
    bytes
}
fn consent_image(service: &Service<OpenAi>) {
    let mut grant = service.snapshot().unwrap().consent.unwrap();
    grant.revision += 1;
    grant.classes.insert(DataClass::Image);
    service.grant_consent(grant).unwrap();
}
fn request_image(service: &Service<OpenAi>, bytes: &[u8]) -> ComposeRequestV2 {
    let mut text = fixture::request(
        service.connection().unwrap(),
        "Describe the synthetic UI.".into(),
    );
    text.identity.schema_version = 2;
    text.policy.consent_revision = service.snapshot().unwrap().consent_revision;
    ComposeRequestV2 {
        text,
        image_evidence: Some(ImageEvidenceV2 {
            image_id: uuid::Uuid::new_v4().to_string(),
            mime: "image/png".into(),
            width: 64,
            height: 32,
            byte_count: bytes.len() as u32,
            preprocessing_revision: IMAGE_PREPROCESSING_REVISION.into(),
            capability_profile_id: "fixture-native-vision".into(),
            capability_profile_revision: 1,
            consent_revision: service.snapshot().unwrap().consent_revision,
        }),
        capability_profile_revision: 1,
        image_reply: None,
    }
}
fn prepared_image(
    service: &Service<OpenAi>,
    deadline: Instant,
) -> (Prepared<OpenAi>, Identity, PolicyStamp) {
    let bytes = png(64, 32);
    let request = request_image(service, &bytes);
    let identity = request.text.identity.clone();
    let policy = request.text.policy.clone();
    let Preparation::Prepared(prepared) = service
        .prepare_image(
            request,
            Zeroizing::new(bytes),
            &identity,
            &policy,
            CancellationToken::new(),
            deadline,
        )
        .unwrap()
    else {
        panic!()
    };
    (*prepared, identity, policy)
}
#[tokio::test]
async fn direct_image_wire_is_typed_and_preview_never_contains_base64() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (prepared, identity, policy) =
        prepared_image(&service, Instant::now() + Duration::from_secs(30));
    let preview = prepared.preview();
    assert!(preview.metadata_only);
    assert!(preview.image_metadata.is_some());
    assert_eq!(preview.image_token_count, Some(5));
    assert!(preview.included_classes.contains(&DataClass::Image));
    assert!(!preview.exact_json.contains("data:image"));
    assert!(!preview.exact_json.contains("iVBOR"));
    assert!(preview.exact_json.contains("metadata_only_image_request"));
    let result = service
        .dispatch(prepared, &preview.preview_id)
        .await
        .unwrap();
    assert!(result.validate(&identity, &policy, &NoCapabilities).is_ok());
    let rows = server.requests.lock().unwrap();
    assert_eq!(rows.len(), 1);
    let wire: Value = serde_json::from_slice(&rows[0].1).unwrap();
    assert_eq!(wire["input"][1]["content"][0]["type"], "input_text");
    assert_eq!(wire["input"][1]["content"][1]["type"], "input_image");
    assert!(wire["input"][1]["content"][1]["image_url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    assert_eq!(wire["input"][1]["content"][1]["detail"], "high");
    assert_eq!(wire["store"], false);
    assert!(wire.get("tools").is_none());
    assert_eq!(rows[0].1.len(), preview.wire_bytes);
}
/// A Command with window text: the text reply task and the window screenshot travel together.
fn command_request_image(service: &Service<OpenAi>, bytes: &[u8]) -> ComposeRequestV2 {
    const WINDOW: &str = "Window: Draft\nQuarterly plan\nRevenue grew 12 percent.";
    let mut request = request_image(service, bytes);
    let text = &mut request.text;
    text.request.text = "summarize this".into();
    text.request.intent = Intent::FluentWriting;
    text.controls.context_scope = ContextScope::ActiveWindow;
    text.evidence = vec![Evidence {
        id: "window".into(),
        method: "window_ax".into(),
        source_identity: "window:window".into(),
        consent_revision: text.policy.consent_revision,
        age_ms: 0,
        bounds: "visible".into(),
        truncated: false,
        text: WINDOW.into(),
    }];
    text.request.reply_task = Some(ReplyTaskData {
        source_context_id: "window".into(),
        source_kind: ReplySourceKind::Unknown,
        chosen_start: 0,
        chosen_end: WINDOW.len() as u32,
        selection: ReplyMessageSelection::UserSelectedSpan,
        user_response_instruction: "summarize this".into(),
        stance: ReplyStance::Custom,
        stance_provenance: ReplyStanceProvenance::ExplicitUserChoice,
        custom_stance: Some(SPOKEN_STANCE.into()),
        grounding: None,
        destination: None,
    });
    request
}
async fn command_wire(service: &Service<OpenAi>, server: &Server) -> (Value, PayloadPreview) {
    // The window text needs its own class beside the screenshot's.
    let mut grant = service.snapshot().unwrap().consent.unwrap();
    grant.revision += 1;
    grant.classes.insert(DataClass::Context);
    service.grant_consent(grant).unwrap();
    let bytes = png(64, 32);
    let request = command_request_image(service, &bytes);
    let identity = request.text.identity.clone();
    let policy = request.text.policy.clone();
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
        panic!("a Command with a screenshot must reach the model")
    };
    let preview = prepared.preview();
    service
        .dispatch(*prepared, &preview.preview_id)
        .await
        .unwrap();
    let rows = server.requests.lock().unwrap();
    (serde_json::from_slice(&rows[0].1).unwrap(), preview)
}
#[tokio::test]
async fn a_command_with_window_text_sends_the_text_task_and_the_screenshot_on_the_direct_wire() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (wire, preview) = command_wire(&service, &server).await;
    let content = &wire["input"][1]["content"];
    assert_eq!(content[1]["type"], "input_image");
    assert!(content[1]["image_url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    let text = content[0]["text"].as_str().unwrap();
    assert!(text.contains("reply_task") && text.contains("Revenue grew 12 percent"));
    assert!(text.contains("image_evidence"));
    assert!(wire["input"][0]["content"][0]["text"]
        .as_str()
        .unwrap()
        .ends_with(jargon_compose::COMMAND_IMAGE_POLICY));
    assert!(preview.metadata_only && !preview.exact_json.contains("iVBOR"));
}
#[tokio::test]
async fn a_command_with_window_text_sends_the_text_task_and_the_screenshot_on_the_router_wire() {
    let server = server(200, router_response(unchanged()), Duration::ZERO, false).await;
    let service = setup_router(&server);
    consent_image(&service);
    let (wire, _) = command_wire(&service, &server).await;
    let content = &wire["messages"][1]["content"];
    assert_eq!(content[1]["type"], "image_url");
    assert!(content[1]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    assert!(content[0]["text"].as_str().unwrap().contains("reply_task"));
}
#[tokio::test]
async fn router_image_wire_pins_processor_and_has_no_fallback() {
    let server = server(200, router_response(unchanged()), Duration::ZERO, false).await;
    let service = setup_router(&server);
    consent_image(&service);
    let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_secs(30));
    let preview = prepared.preview();
    service
        .dispatch(prepared, &preview.preview_id)
        .await
        .unwrap();
    let rows = server.requests.lock().unwrap();
    let wire: Value = serde_json::from_slice(&rows[0].1).unwrap();
    assert_eq!(wire["messages"][1]["content"][1]["type"], "image_url");
    assert!(wire["messages"][1]["content"][1]["image_url"]["url"]
        .as_str()
        .unwrap()
        .starts_with("data:image/png;base64,"));
    assert_eq!(wire["provider"]["only"], json!(["openai"]));
    assert_eq!(wire["provider"]["allow_fallbacks"], false);
    assert_eq!(wire["plugins"], json!([]));
    assert_eq!(wire["transforms"], json!([]));
    assert!(!preview.exact_json.contains("base64"));
}
#[tokio::test]
async fn separate_image_consent_required_and_v1_cannot_bypass() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    let bytes = png(64, 32);
    let r = request_image(&service, &bytes);
    let i = r.text.identity.clone();
    let p = r.text.policy.clone();
    assert_eq!(
        service
            .prepare_image(
                r,
                Zeroizing::new(bytes),
                &i,
                &p,
                CancellationToken::new(),
                Instant::now() + Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .code,
        ErrorCode::ConsentRequired
    );
    consent_image(&service);
    let bytes = png(64, 32);
    let mut r = request_image(&service, &bytes);
    r.text.identity.schema_version = 1;
    r.text.controls.literal = true;
    let i = r.text.identity.clone();
    let p = r.text.policy.clone();
    assert_eq!(
        service
            .prepare_image(
                r,
                Zeroizing::new(bytes),
                &i,
                &p,
                CancellationToken::new(),
                Instant::now() + Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .code,
        ErrorCode::Compile
    );
    assert!(server.requests.lock().unwrap().is_empty());
}
#[tokio::test]
async fn decoder_rejects_forged_dimensions_corruption_and_unbounded_metadata() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let bytes = png(64, 32);
    for variant in 0..5 {
        let mut r = request_image(&service, &bytes);
        let mut supplied = bytes.clone();
        match variant {
            0 => r.image_evidence.as_mut().unwrap().width = 65,
            1 => r.image_evidence.as_mut().unwrap().byte_count += 1,
            2 => r.image_evidence.as_mut().unwrap().width = 2049,
            3 => {
                let n = supplied.len();
                supplied[n - 5] ^= 0xff;
            }
            _ => r.image_evidence.as_mut().unwrap().preprocessing_revision = "unknown".into(),
        };
        let i = r.text.identity.clone();
        let p = r.text.policy.clone();
        assert_eq!(
            service
                .prepare_image(
                    r,
                    Zeroizing::new(supplied),
                    &i,
                    &p,
                    CancellationToken::new(),
                    Instant::now() + Duration::from_secs(30)
                )
                .err()
                .unwrap()
                .code,
            ErrorCode::UnsupportedModality
        );
    }
    assert!(server.requests.lock().unwrap().is_empty());
}
#[tokio::test]
async fn image_expiry_cancels_before_network_and_during_response() {
    // The deadlines are generous on purpose: preparing an image in a debug build on a busy
    // machine can take longer than the tens of milliseconds this test once allowed, which made
    // it fail by itself (it did on the base commit too).
    let server = server(200, response(unchanged()), Duration::from_secs(5), false).await;
    let (service, _) = setup(&server, Duration::from_secs(10));
    consent_image(&service);
    let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_millis(400));
    let id = prepared.preview().preview_id;
    tokio::time::sleep(Duration::from_millis(450)).await;
    assert_eq!(
        service.dispatch(prepared, &id).await.err().unwrap().code,
        ErrorCode::ExpiredPreview
    );
    assert!(server.requests.lock().unwrap().is_empty());
    let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_millis(400));
    let id = prepared.preview().preview_id;
    let start = Instant::now();
    let error = service.dispatch(prepared, &id).await.err().unwrap();
    assert_eq!(error.code, ErrorCode::Timeout);
    assert!(error.request_may_have_been_received);
    assert!(start.elapsed() < Duration::from_secs(2));
}
#[tokio::test]
async fn image_cancel_and_changed_consent_never_send_or_retry() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_secs(30));
    let id = prepared.preview().preview_id;
    service.revoke_consent().unwrap();
    assert_eq!(
        service.dispatch(prepared, &id).await.err().unwrap().code,
        ErrorCode::Cancelled
    );
    assert!(server.requests.lock().unwrap().is_empty());
}
#[tokio::test]
async fn image_http_errors_return_once_without_repair_or_fallback() {
    for (status, code) in [
        (302, ErrorCode::RedirectRejected),
        (429, ErrorCode::RateLimited),
        (500, ErrorCode::ProviderUnavailable),
    ] {
        let server = server(
            status,
            json!({"error":{"code":"fixture"}}),
            Duration::ZERO,
            status == 302,
        )
        .await;
        let (service, _) = setup(&server, Duration::from_secs(1));
        consent_image(&service);
        let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_secs(30));
        let id = prepared.preview().preview_id;
        assert_eq!(
            service.dispatch(prepared, &id).await.err().unwrap().code,
            code
        );
        assert_eq!(server.requests.lock().unwrap().len(), 1);
    }
}
#[test]
fn documented_patch_estimator_uses_current_revision_and_native_caps() {
    assert_eq!(image_token_upper_bound(1024, 1024), Some(1660));
    assert_eq!(image_token_upper_bound(2048, 976), Some(3216));
    assert_eq!(image_token_upper_bound(2048, 2048), None);
    assert_eq!(image_token_upper_bound(0, 1), None);
    assert_eq!(image_token_upper_bound(2049, 1), None);
}
#[tokio::test]
async fn image_result_received_before_expiry_cannot_review_after_lease() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (prepared, identity, policy) =
        prepared_image(&service, Instant::now() + Duration::from_millis(100));
    let id = prepared.preview().preview_id;
    let result = service.dispatch(prepared, &id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(110)).await;
    assert_eq!(
        result
            .validate(&identity, &policy, &NoCapabilities)
            .err()
            .unwrap()
            .code,
        ErrorCode::Cancelled
    );
    assert_eq!(server.requests.lock().unwrap().len(), 1);
}
#[tokio::test]
async fn image_preview_wrong_id_and_corrupt_png_never_dispatch() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_secs(30));
    assert_eq!(
        service
            .dispatch(prepared, "another-preview")
            .await
            .err()
            .unwrap()
            .code,
        ErrorCode::PreviewMismatch
    );
    let bytes = png(64, 32);
    let mut request = request_image(&service, &bytes);
    let oversized = vec![0; MAX_IMAGE_BYTES + 1];
    request.image_evidence.as_mut().unwrap().byte_count = oversized.len() as u32;
    let identity = request.text.identity.clone();
    let policy = request.text.policy.clone();
    assert_eq!(
        service
            .prepare_image(
                request,
                Zeroizing::new(oversized),
                &identity,
                &policy,
                CancellationToken::new(),
                Instant::now() + Duration::from_secs(30)
            )
            .err()
            .unwrap()
            .code,
        ErrorCode::UnsupportedModality
    );
    assert!(server.requests.lock().unwrap().is_empty());
}
#[test]
fn wire_cap_and_metadata_budget_are_independent() {
    let wire = crate::protocol::image_body_for(
        crate::native_protocol::OpenAi::Direct,
        "policy",
        "{}",
        "{}",
        &vec![0; MAX_IMAGE_BYTES],
    )
    .unwrap();
    assert!(wire.len() <= MAX_IMAGE_WIRE_BYTES);
    assert!(wire.len() > MAX_IMAGE_BYTES);
    assert_eq!(
        crate::protocol::image_body_for(
            crate::native_protocol::OpenAi::Direct,
            "policy",
            "{}",
            "{}",
            &vec![0; MAX_IMAGE_BYTES + 1]
        )
        .err()
        .unwrap()
        .code,
        ErrorCode::UnsupportedModality
    );
}

#[tokio::test]
async fn native_source_guard_denies_private_send_after_preflight() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (prepared, _, _) = prepared_image(&service, Instant::now() + Duration::from_secs(60));
    let id = prepared.preview().preview_id;
    let called = std::sync::atomic::AtomicBool::new(false);
    let result = service
        .dispatch_guarded(prepared, &id, || {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            false
        })
        .await;
    assert_eq!(result.err().unwrap().code, ErrorCode::Cancelled);
    assert!(called.load(std::sync::atomic::Ordering::SeqCst));
    assert!(server.requests.lock().unwrap().is_empty());
}

async fn prompt_image_wire(
    server: &Server,
    service: &Service<OpenAi>,
    perspective: Perspective,
    custom_role: Option<CustomRole>,
) -> (Value, String) {
    let bytes = png(64, 32);
    let mut request = request_image(service, &bytes);
    request.text.request.intent = Intent::Prompt;
    request.text.controls.perspective = perspective;
    request.text.controls.custom_role = custom_role;
    let identity = request.text.identity.clone();
    let policy = request.text.policy.clone();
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
        panic!()
    };
    let preview = prepared.preview();
    service
        .dispatch(*prepared, &preview.preview_id)
        .await
        .unwrap();
    let rows = server.requests.lock().unwrap();
    assert_eq!(rows.len(), 1);
    // The image preview is metadata-only, so the captured bytes are the source of truth;
    // the metadata preview must carry the same policy text the wire does.
    (
        serde_json::from_slice(&rows[0].1).unwrap(),
        preview.exact_json,
    )
}
#[tokio::test]
async fn prompt_roles_reach_direct_image_system_input() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let role = tax_role();
    let (wire, preview) =
        prompt_image_wire(&server, &service, Perspective::Custom, Some(role.clone())).await;
    let system = wire["input"][0]["content"][0]["text"].as_str().unwrap();
    let user = wire["input"][1]["content"][0]["text"].as_str().unwrap();
    assert_eq!(wire["input"][0]["content"][0]["type"], "input_text");
    assert_role_split(system, user, Perspective::Custom, Some(&role));
    assert!(preview.contains("Always name the tax year and filing status."));
}
#[tokio::test]
async fn prompt_lawyer_reaches_direct_image_system_input() {
    let server = server(200, response(unchanged()), Duration::ZERO, false).await;
    let (service, _) = setup(&server, Duration::from_secs(1));
    consent_image(&service);
    let (wire, _) = prompt_image_wire(&server, &service, Perspective::Lawyer, None).await;
    assert_role_split(
        wire["input"][0]["content"][0]["text"].as_str().unwrap(),
        wire["input"][1]["content"][0]["text"].as_str().unwrap(),
        Perspective::Lawyer,
        None,
    );
}
#[tokio::test]
async fn prompt_roles_reach_router_image_system_message() {
    let server = server(200, router_response(unchanged()), Duration::ZERO, false).await;
    let service = setup_router(&server);
    consent_image(&service);
    let role = tax_role();
    let (wire, _) =
        prompt_image_wire(&server, &service, Perspective::Custom, Some(role.clone())).await;
    assert_eq!(wire["messages"][0]["content"][0]["type"], "text");
    assert_role_split(
        wire["messages"][0]["content"][0]["text"].as_str().unwrap(),
        wire["messages"][1]["content"][0]["text"].as_str().unwrap(),
        Perspective::Custom,
        Some(&role),
    );
    let (wire, _) = {
        let server = self::server(200, router_response(unchanged()), Duration::ZERO, false).await;
        let service = setup_router(&server);
        consent_image(&service);
        prompt_image_wire(&server, &service, Perspective::Lawyer, None).await
    };
    assert_role_split(
        wire["messages"][0]["content"][0]["text"].as_str().unwrap(),
        wire["messages"][1]["content"][0]["text"].as_str().unwrap(),
        Perspective::Lawyer,
        None,
    );
}
