use super::*;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
fn fixture() -> Value {
    // Shaped like the public endpoints reply: the endpoint is named after a dated snapshot.
    json!({"data":{"id":OPENROUTER_MODEL,"endpoints":[{"tag":"openai","provider_name":"OpenAI","name":format!("OpenAI | {OPENROUTER_MODEL}-20260922"),"context_length":1050000,"max_completion_tokens":128000,"status":0,"supported_parameters":["reasoning","max_tokens","response_format","structured_outputs"]}]}})
}
#[test]
fn exact_pinned_public_metadata_required() {
    let v = fixture();
    jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(&v).unwrap()).unwrap();
    for field in [
        "name",
        "context_length",
        "max_completion_tokens",
        "status",
        "supported_parameters",
    ] {
        let mut v = fixture();
        v["data"]["endpoints"][0][field] = json!(null);
        assert_eq!(
            jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(&v).unwrap())
                .unwrap_err()
                .code,
            ErrorCode::RoutingChanged
        )
    }
    // A dated snapshot of the pinned model is the pinned model; another model is not.
    let mut v = fixture();
    v["data"]["endpoints"][0]["name"] = json!(format!("OpenAI | {OPENROUTER_MODEL}-pro"));
    assert_eq!(
        jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(&v).unwrap())
            .unwrap_err()
            .code,
        ErrorCode::RoutingChanged
    );
    // The request sets `reasoning`, so an endpoint that does not list it is refused.
    let mut v = fixture();
    v["data"]["endpoints"][0]["supported_parameters"] =
        json!(["max_tokens", "response_format", "structured_outputs"]);
    assert_eq!(
        jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(&v).unwrap())
            .unwrap_err()
            .code,
        ErrorCode::RoutingChanged
    );
    let mut v = fixture();
    v["data"]["endpoints"][0]["tag"] = json!("azure");
    assert_eq!(
        jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(&v).unwrap())
            .unwrap_err()
            .code,
        ErrorCode::DisallowedProcessor
    );
    let mut v = fixture();
    v["data"]["id"] = json!("openrouter/auto");
    assert_eq!(
        jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(&v).unwrap())
            .unwrap_err()
            .code,
        ErrorCode::UnavailableModel
    );
}
async fn server(
    replies: Vec<(u16, Value, Duration)>,
) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/metadata", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(vec![]));
    let capture = requests.clone();
    let task = tokio::spawn(async move {
        for (status, value, delay) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = vec![];
            let mut buf = [0; 2048];
            loop {
                let n = socket.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                bytes.extend_from_slice(&buf[..n]);
                if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            capture
                .lock()
                .unwrap()
                .push(String::from_utf8(bytes).unwrap());
            tokio::time::sleep(delay).await;
            let body = value.to_string();
            let header=format!("HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nLocation: https://example.invalid/redirect\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
            let _ = socket.write_all(header.as_bytes()).await;
            let _ = socket.write_all(body.as_bytes()).await;
        }
    });
    (url, requests, task)
}
#[tokio::test]
async fn public_preflight_has_no_credential_or_private_body_and_rechecks_drift() {
    let mut changed = fixture();
    changed["data"]["endpoints"][0]["provider_name"] = json!("Azure");
    let (url, requests, task) = server(vec![
        (200, fixture(), Duration::ZERO),
        (200, changed, Duration::ZERO),
    ])
    .await;
    let metadata = metadata::Metadata::local(url);
    metadata
        .check(Check::Text, std::future::pending())
        .await
        .unwrap();
    assert_eq!(
        metadata
            .check(Check::Text, std::future::pending())
            .await
            .unwrap_err()
            .code,
        ErrorCode::RoutingChanged
    );
    task.await.unwrap();
    let rows = requests.lock().unwrap();
    assert_eq!(rows.len(), 2);
    for row in rows.iter() {
        assert!(row.starts_with("GET /metadata "));
        assert!(!row.to_lowercase().contains("authorization"));
        assert!(!row.contains("synthetic-private"));
        assert!(row.ends_with("\r\n\r\n"));
    }
}
#[tokio::test]
async fn redirects_and_unavailable_models_stop_before_inference() {
    for (status, expected) in [
        (302, ErrorCode::RedirectRejected),
        (404, ErrorCode::UnavailableModel),
        (429, ErrorCode::RateLimited),
    ] {
        let (url, _, task) = server(vec![(status, json!({}), Duration::ZERO)]).await;
        assert_eq!(
            metadata::Metadata::local(url)
                .check(Check::Text, std::future::pending())
                .await
                .unwrap_err()
                .code,
            expected
        );
        task.await.unwrap();
    }
}
#[tokio::test]
async fn metadata_cancellation_has_no_paid_request_uncertainty() {
    let (url, requests, task) = server(vec![(200, fixture(), Duration::from_secs(1))]).await;
    let metadata = metadata::Metadata::local(url);
    let cancel = CancellationToken::new();
    let c = cancel.clone();
    let pending = tokio::spawn(async move { metadata.check(Check::Text, c.cancelled()).await });
    while requests.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    cancel.cancel();
    let err = pending.await.unwrap().unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);
    assert!(!err.request_may_have_been_received);
    assert!(!err.usage_may_have_been_charged);
    task.abort();
}
#[tokio::test]
async fn service_revocation_cancels_pending_public_check_without_keychain_or_inference() {
    let (url, requests, task) = server(vec![(200, fixture(), Duration::from_secs(1))]).await;
    let mut service = OpenRouterService::new(
        Profile {
            profile_id: "49c12969-845b-46c3-858a-8f5bd40baf22".into(),
            revision: 1,
        },
        OpenRouterProfile::openai_only(),
    )
    .unwrap();
    service.metadata = metadata::Metadata::local(url);
    let worker = service.clone();
    let pending = tokio::spawn(async move { worker.check_route(CancellationToken::new()).await });
    while requests.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    service.revoke_consent().unwrap();
    let error = pending.await.unwrap().unwrap_err();
    assert_eq!(error.code, ErrorCode::Cancelled);
    assert!(!error.request_may_have_been_received && !error.usage_may_have_been_charged);
    let snapshot = service.snapshot().unwrap();
    assert!(snapshot.route_metadata.available.is_none());
    assert!(!snapshot.connection.credential_stored && snapshot.connection.consent.is_none());
    task.abort();
}
fn image_fixture() -> Value {
    let mut value = fixture();
    value["data"]["architecture"] =
        json!({"input_modalities":["text","image"],"output_modalities":["text"]});
    value
}
#[test]
fn image_capability_requires_explicit_modalities_and_exact_processor() {
    jargon_direct_api::verify_openrouter_image_metadata(
        &serde_json::to_vec(&image_fixture()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        jargon_direct_api::verify_openrouter_image_metadata(
            &serde_json::to_vec(&fixture()).unwrap()
        )
        .unwrap_err()
        .code,
        ErrorCode::UnsupportedModality
    );
    for modalities in [json!(["text"]), json!(["image"]), json!(null)] {
        let mut v = image_fixture();
        v["data"]["architecture"]["input_modalities"] = modalities;
        assert_eq!(
            jargon_direct_api::verify_openrouter_image_metadata(&serde_json::to_vec(&v).unwrap())
                .unwrap_err()
                .code,
            ErrorCode::UnsupportedModality
        );
    }
    let mut v = image_fixture();
    v["data"]["endpoints"][0]["tag"] = json!("fallback");
    assert_eq!(
        jargon_direct_api::verify_openrouter_image_metadata(&serde_json::to_vec(&v).unwrap())
            .unwrap_err()
            .code,
        ErrorCode::DisallowedProcessor
    );
}
#[tokio::test]
async fn image_route_preflight_rechecks_modality_without_credentials_or_image_bytes() {
    let mut changed = image_fixture();
    changed["data"]["architecture"]["input_modalities"] = json!(["text"]);
    let (url, requests, task) = server(vec![
        (200, image_fixture(), Duration::ZERO),
        (200, changed, Duration::ZERO),
    ])
    .await;
    let metadata = metadata::Metadata::local(url);
    metadata
        .check(Check::Image, std::future::pending())
        .await
        .unwrap();
    assert_eq!(
        metadata
            .check(Check::Image, std::future::pending())
            .await
            .unwrap_err()
            .code,
        ErrorCode::UnsupportedModality
    );
    task.await.unwrap();
    for request in requests.lock().unwrap().iter() {
        assert!(request.starts_with("GET /metadata "));
        assert!(!request.to_lowercase().contains("authorization"));
        assert!(!request.contains("base64"));
        assert!(!request.contains("image_id"));
    }
}

#[tokio::test]
async fn image_failure_does_not_mark_a_verified_text_route_unavailable() {
    let mut changed = fixture();
    changed["data"]["endpoints"][0]["tag"] = json!("azure");
    let (url, _, task) = server(vec![
        (200, fixture(), Duration::ZERO),
        (200, fixture(), Duration::ZERO),
        (200, changed, Duration::ZERO),
    ])
    .await;
    let mut service = OpenRouterService::new(
        Profile {
            profile_id: "49c12969-845b-46c3-858a-8f5bd40baf22".into(),
            revision: 1,
        },
        OpenRouterProfile::openai_only(),
    )
    .unwrap();
    service.metadata = metadata::Metadata::local(url);

    service.check_route(CancellationToken::new()).await.unwrap();
    assert_eq!(
        service
            .check_image_route(CancellationToken::new())
            .await
            .unwrap_err()
            .code,
        ErrorCode::UnsupportedModality
    );
    let status = service.snapshot().unwrap().route_metadata;
    assert_eq!(status.available, Some(true));
    assert_eq!(status.image_available, Some(false));
    assert!(status.error.is_none());
    assert_eq!(
        service
            .check_image_route(CancellationToken::new())
            .await
            .unwrap_err()
            .code,
        ErrorCode::DisallowedProcessor
    );
    let status = service.snapshot().unwrap().route_metadata;
    assert_eq!(status.available, Some(false));
    assert_eq!(status.image_available, Some(false));
    assert_eq!(status.error, Some(ErrorCode::DisallowedProcessor));
    task.await.unwrap();
}
#[tokio::test]
async fn image_route_cancel_does_not_retry() {
    let (url, requests, task) =
        server(vec![(200, image_fixture(), Duration::from_millis(100))]).await;
    let metadata = metadata::Metadata::local(url);
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(15)).await;
        trigger.cancel();
    });
    assert_eq!(
        metadata
            .check(Check::Image, cancel.cancelled())
            .await
            .unwrap_err()
            .code,
        ErrorCode::Cancelled
    );
    task.await.unwrap();
    assert_eq!(requests.lock().unwrap().len(), 1);
}
#[test]
fn route_limits_need_room_for_the_request_not_an_exact_match() {
    let verify = |v: &Value| {
        jargon_direct_api::verify_openrouter_metadata(&serde_json::to_vec(v).unwrap())
            .map_err(|error| error.code)
    };
    let mut raised = fixture();
    raised["data"]["endpoints"][0]["context_length"] = json!(2_000_000);
    raised["data"]["endpoints"][0]["max_completion_tokens"] = json!(256_000);
    assert_eq!(verify(&raised), Ok(()));
    let mut short = fixture();
    short["data"]["endpoints"][0]["context_length"] = json!(jargon_direct_api::CONTEXT_TOKENS - 1);
    assert_eq!(verify(&short), Err(ErrorCode::RoutingChanged));
    let mut short = fixture();
    short["data"]["endpoints"][0]["max_completion_tokens"] =
        json!(jargon_direct_api::OUTPUT_TOKENS - 1);
    assert_eq!(verify(&short), Err(ErrorCode::RoutingChanged));
}
#[tokio::test]
async fn one_rewrite_fetches_the_route_once_and_an_explicit_check_fetches_again() {
    let (url, requests, task) = server(vec![
        (200, image_fixture(), Duration::ZERO),
        (200, fixture(), Duration::ZERO),
    ])
    .await;
    let mut service = OpenRouterService::new(
        Profile {
            profile_id: "49c12969-845b-46c3-858a-8f5bd40baf22".into(),
            revision: 1,
        },
        OpenRouterProfile::openai_only(),
    )
    .unwrap();
    service.metadata = metadata::Metadata::local(url);
    // Prepare, then send: an image rewrite's two preflights, and a text one after it.
    let open = CancellationToken::new();
    service
        .verify_recent(Until::Token(&open), Check::Image)
        .await
        .unwrap();
    service
        .verify_recent(Until::Token(&open), Check::Image)
        .await
        .unwrap();
    service
        .verify_recent(Until::Token(&open), Check::Text)
        .await
        .unwrap();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert_eq!(requests.lock().unwrap().len(), 1);
    assert_eq!(
        service
            .verify_recent(Until::Token(&cancelled), Check::Text)
            .await
            .unwrap_err()
            .code,
        ErrorCode::Cancelled
    );
    service.check_route(CancellationToken::new()).await.unwrap();
    assert_eq!(requests.lock().unwrap().len(), 2);
    task.await.unwrap();
}

/// A poisoned route lock must not stop a revoke, cancel or disconnect from purging consent
/// and the key held in memory.
#[test]
fn a_poisoned_route_lock_still_purges_consent_and_the_key() {
    let inner = jargon_direct_api::test_support::openrouter_in_memory(
        Profile {
            profile_id: "6f1c2a3e-0b4d-4c5e-9f60-7a8b9c0d1e2f".into(),
            revision: 1,
        },
        OpenRouterProfile::openai_only(),
    )
    .unwrap();
    let service = OpenRouterService::around(inner);
    service
        .set_key(ApiKey::new("sk-or-synthetic".into()).unwrap())
        .unwrap();
    let grant = |revision| ConsentGrant {
        revision,
        profile_id: "6f1c2a3e-0b4d-4c5e-9f60-7a8b9c0d1e2f".into(),
        profile_revision: 1,
        origin: OPENROUTER_ORIGIN.into(),
        model: OPENROUTER_MODEL.into(),
        classes: [DataClass::Request, DataClass::Preferences].into(),
    };
    service.grant_consent(grant(1)).unwrap();
    let route = service.route.clone();
    std::thread::spawn(move || {
        let _held = route.lock().unwrap();
        panic!("poison the route lock");
    })
    .join()
    .unwrap_err();
    service.revoke_consent().unwrap();
    let connection = service.snapshot().unwrap().connection;
    assert!(connection.consent.is_none());
    service.cancel_current().unwrap();
    service.disconnect().unwrap();
    assert!(!service.snapshot().unwrap().connection.credential_stored);
}
