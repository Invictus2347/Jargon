//! Ollama / LM Studio detection, request shape, warm-up, streaming and the
//! connection test, against an in-process fixture that imitates each server.
use super::tests::request;
use super::*;
use jargon_compose::*;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// What the fixture answers for one path.
#[derive(Clone)]
enum Route {
    Json(Value),
    /// A server-sent-event body written in these pieces (so a line can span reads).
    Sse(Vec<String>),
    /// Writes the headers and some events, then goes silent.
    SseThenStall(Vec<String>),
    /// Writes the headers, stays silent for this long, then streams the events.
    SseAfter(Duration, Vec<String>),
    Status(u16),
    /// `/api/show`: the capabilities of each model, by name.
    Capabilities(Vec<(&'static str, Vec<&'static str>)>),
}
struct Fixture {
    origin: String,
    routes: Arc<Mutex<HashMap<String, Route>>>,
    seen: Arc<Mutex<Vec<(String, Value)>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Fixture {
    fn set(&self, path: &str, route: Route) {
        self.routes.lock().unwrap().insert(path.into(), route);
    }
    fn bodies(&self, path: &str) -> Vec<Value> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| b.clone())
            .collect()
    }
    fn count(&self, path: &str) -> usize {
        self.bodies(path).len()
    }
}
const RESULT: &str =
    r#"{"status":"unchanged","reason_code":"already_clear","resolved_perspective":"neutral"}"#;

fn event(delta: &str, finish: Option<&str>) -> String {
    let choice = json!({"index":0,"delta":{"content":delta},"finish_reason":finish});
    format!("data: {}\n\n", json!({"choices":[choice]}))
}
fn usage_event(prompt: u64) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[],"usage":{"prompt_tokens":prompt,"completion_tokens":20}})
    )
}
/// The reply as a stream: content split into small deltas, a finish, usage, `[DONE]`.
fn stream_of(content: &str) -> Vec<String> {
    let mut pieces: Vec<String> = content
        .as_bytes()
        .chunks(9)
        .map(|c| event(std::str::from_utf8(c).unwrap(), None))
        .collect();
    pieces.push(event("", Some("stop")));
    pieces.push(usage_event(2500));
    pieces.push("data: [DONE]\n\n".into());
    pieces
}
fn ollama_routes() -> HashMap<String, Route> {
    let mut routes = HashMap::new();
    routes.insert(
        "/api/version".into(),
        Route::Json(json!({"version":"0.13.5"})),
    );
    routes.insert(
        "/v1/models".into(),
        Route::Json(json!({"object":"list","data":[
            {"id":"qwen2.5:3b","object":"model"},
            {"id":"gemma3:4b","object":"model"},
            {"id":"nomic-embed-text:latest","object":"model"}]})),
    );
    routes.insert("/api/show".into(), Route::Status(500));
    routes.insert(
        "/api/chat".into(),
        Route::Json(json!({"done":true,"done_reason":"load"})),
    );
    routes.insert("/v1/chat/completions".into(), Route::Sse(stream_of(RESULT)));
    routes
}
fn lm_studio_routes() -> HashMap<String, Route> {
    let mut routes = HashMap::new();
    routes.insert(
        "/v1/models".into(),
        Route::Json(json!({"object":"list","data":[
            {"id":"qwen2.5-3b-instruct","object":"model"},
            {"id":"qwen2-vl-7b","object":"model"},
            {"id":"text-embedding-nomic","object":"model"}]})),
    );
    routes.insert(
        "/api/v0/models".into(),
        Route::Json(json!({"object":"list","data":[
            {"id":"qwen2.5-3b-instruct","type":"llm"},
            {"id":"qwen2-vl-7b","type":"vlm"},
            {"id":"text-embedding-nomic","type":"embeddings"}]})),
    );
    routes.insert(
        "/v1/chat/completions".into(),
        Route::Json(json!({"model":"qwen2.5-3b-instruct","choices":[{"index":0,
            "finish_reason":"stop","message":{"role":"assistant","content":RESULT}}],
            "usage":{"prompt_tokens":2500,"completion_tokens":20}})),
    );
    routes
}
async fn fixture(routes: HashMap<String, Route>) -> Fixture {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let routes = Arc::new(Mutex::new(routes));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (r, s) = (routes.clone(), seen.clone());
    let task = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let (r, s) = (r.clone(), s.clone());
            tokio::spawn(async move {
                let mut bytes = Vec::new();
                let end = loop {
                    let mut buffer = [0u8; 4096];
                    let Ok(n) = stream.read(&mut buffer).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&buffer[..n]);
                    if let Some(n) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        break n + 4;
                    }
                };
                let header = String::from_utf8_lossy(&bytes[..end]).to_string();
                let lower = header.to_ascii_lowercase();
                let path = header.split_whitespace().nth(1).unwrap().to_owned();
                let length = lower
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok())
                    .unwrap_or(0);
                while bytes.len() < end + length {
                    let mut b = [0u8; 4096];
                    let Ok(n) = stream.read(&mut b).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    bytes.extend_from_slice(&b[..n]);
                }
                let body: Value =
                    serde_json::from_slice(&bytes[end..end + length]).unwrap_or(Value::Null);
                s.lock().unwrap().push((path.clone(), body.clone()));
                let route = r.lock().unwrap().get(&path).cloned();
                match route {
                    None | Some(Route::Status(404)) => {
                        write_json(&mut stream, "404 Not Found", &json!({"error":"no"})).await
                    }
                    Some(Route::Status(code)) => {
                        write_json(&mut stream, &format!("{code} Error"), &json!({"error":"x"}))
                            .await
                    }
                    Some(Route::Json(v)) => write_json(&mut stream, "200 OK", &v).await,
                    Some(Route::Capabilities(models)) => {
                        let asked = body["model"].as_str().unwrap_or_default();
                        match models.iter().find(|(name, _)| *name == asked) {
                            Some((_, list)) => {
                                write_json(&mut stream, "200 OK", &json!({"capabilities":list}))
                                    .await
                            }
                            None => write_json(&mut stream, "404 Not Found", &json!({})).await,
                        }
                    }
                    Some(Route::Sse(pieces))
                    | Some(Route::SseThenStall(pieces))
                    | Some(Route::SseAfter(_, pieces)) => {
                        let (stall, wait) = match r.lock().unwrap().get(&path) {
                            Some(Route::SseThenStall(_)) => (true, None),
                            Some(Route::SseAfter(wait, _)) => (false, Some(*wait)),
                            _ => (false, None),
                        };
                        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(head.as_bytes()).await;
                        let _ = stream.flush().await;
                        if let Some(wait) = wait {
                            tokio::time::sleep(wait).await;
                        }
                        for piece in pieces {
                            // Split every piece in two so lines straddle reads.
                            let mid = piece.len() / 2;
                            let _ = stream.write_all(&piece.as_bytes()[..mid]).await;
                            let _ = stream.flush().await;
                            tokio::time::sleep(Duration::from_millis(2)).await;
                            let _ = stream.write_all(&piece.as_bytes()[mid..]).await;
                            let _ = stream.flush().await;
                        }
                        if stall {
                            let mut b = [0u8; 1];
                            let _ = stream.read(&mut b).await;
                        }
                    }
                }
            });
        }
    });
    Fixture {
        origin,
        routes,
        seen,
        task,
    }
}
async fn write_json(stream: &mut tokio::net::TcpStream, status: &str, body: &Value) {
    let body = serde_json::to_vec(body).unwrap();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(&body).await;
}
fn profile(origin: &str, model: &str) -> ConnectionProfile {
    ConnectionProfile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
        origin: origin.into(),
        model: model.into(),
        output_tokens: 768,
        route_consent_reference: "explicit-test".into(),
        protocol: Protocol::OpenAi,
    }
}
async fn connected(f: &Fixture, model: &str) -> LocalEndpointService {
    let service = LocalEndpointService::new().unwrap();
    service
        .connect(profile(&f.origin, model), CancellationToken::new())
        .await
        .unwrap();
    service
}
async fn prepared(service: &LocalEndpointService) -> (PreparedLocal, Identity, PolicyStamp) {
    let r = request(service.connection().unwrap());
    let (id, policy) = (r.identity.clone(), r.policy.clone());
    let LocalPreparation::Prepared(p) = service
        .prepare(r, &id, &policy, CancellationToken::new())
        .await
        .unwrap()
    else {
        panic!("prepared")
    };
    (*p, id, policy)
}
fn ollama_with_capabilities() -> HashMap<String, Route> {
    let mut routes = ollama_routes();
    routes.insert(
        "/api/show".into(),
        Route::Capabilities(vec![
            ("qwen2.5:3b", vec!["completion", "tools"]),
            ("gemma3:4b", vec!["completion", "vision"]),
            ("nomic-embed-text:latest", vec!["embedding"]),
        ]),
    );
    routes
}

#[tokio::test]
async fn ollama_is_recognised_and_its_chat_models_are_listed() {
    let f = fixture(ollama_with_capabilities()).await;
    let info = LocalEndpointService::new()
        .unwrap()
        .inspect(&f.origin, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(info.kind, ServerKind::Ollama);
    // The embedding model is dropped: it has no `completion` capability.
    assert_eq!(
        info.models,
        vec![
            LocalModel {
                id: "qwen2.5:3b".into(),
            },
            LocalModel {
                id: "gemma3:4b".into(),
            },
        ]
    );
    assert_eq!(f.count("/api/show"), 3);
}

#[tokio::test]
async fn an_embedding_only_model_is_dropped_even_when_its_name_does_not_say_so() {
    let mut routes = ollama_with_capabilities();
    routes.insert(
        "/v1/models".into(),
        Route::Json(json!({"object":"list","data":[{"id":"qwen2.5:3b"},{"id":"bge-m3:latest"}]})),
    );
    routes.insert(
        "/api/show".into(),
        Route::Capabilities(vec![
            ("qwen2.5:3b", vec!["completion"]),
            ("bge-m3:latest", vec!["embedding"]),
        ]),
    );
    let f = fixture(routes).await;
    let info = LocalEndpointService::new()
        .unwrap()
        .inspect(&f.origin, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(info.models.len(), 1);
    assert_eq!(info.models[0].id, "qwen2.5:3b");
}

#[tokio::test]
async fn a_server_that_cannot_describe_models_still_lists_its_chat_models() {
    // `/api/show` answers 500 in the default routes.
    let f = fixture(ollama_routes()).await;
    let info = LocalEndpointService::new()
        .unwrap()
        .inspect(&f.origin, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        info.models,
        vec![
            LocalModel {
                id: "qwen2.5:3b".into(),
            },
            LocalModel {
                id: "gemma3:4b".into(),
            },
        ]
    );
}

#[tokio::test]
async fn lm_studio_is_recognised_and_its_embedding_models_are_left_out() {
    let f = fixture(lm_studio_routes()).await;
    let info = LocalEndpointService::new()
        .unwrap()
        .inspect(&f.origin, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(info.kind, ServerKind::LmStudio);
    assert_eq!(
        info.models,
        vec![
            LocalModel {
                id: "qwen2.5-3b-instruct".into(),
            },
            LocalModel {
                id: "qwen2-vl-7b".into(),
            },
        ]
    );
}

#[tokio::test]
async fn a_running_server_with_no_models_is_an_empty_list_not_an_error() {
    let mut routes = ollama_routes();
    routes.insert(
        "/v1/models".into(),
        Route::Json(json!({"object":"list","data":null})),
    );
    let f = fixture(routes).await;
    let info = LocalEndpointService::new()
        .unwrap()
        .inspect(&f.origin, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(info.kind, ServerKind::Ollama);
    assert!(info.models.is_empty());
}

#[tokio::test]
async fn nothing_listening_is_reported_as_an_unavailable_server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let result = LocalEndpointService::new()
        .unwrap()
        .inspect(&origin, CancellationToken::new())
        .await;
    assert_eq!(result, Err(EndpointError::ServerUnavailable));
}

#[test]
fn each_runtime_names_its_default_address_and_an_exact_pull_command() {
    assert_eq!(Runtime::Ollama.default_origin(), "http://127.0.0.1:11434");
    assert_eq!(Runtime::LmStudio.default_origin(), "http://127.0.0.1:1234");
    assert_eq!(Runtime::Ollama.pull_command(), "ollama pull qwen2.5:3b");
    assert_eq!(
        Runtime::LmStudio.pull_command(),
        "lms get qwen2.5-3b-instruct"
    );
    assert_eq!(
        Runtime::from_origin("http://127.0.0.1:11434/"),
        Some(Runtime::Ollama)
    );
    assert_eq!(Runtime::from_origin("http://127.0.0.1:8080"), None);
}

#[tokio::test]
async fn an_ollama_rewrite_streams_and_asks_the_server_to_keep_the_model_loaded() {
    let f = fixture(ollama_with_capabilities()).await;
    // Reasoning preamble, a fence and deltas that split mid-token still validate.
    f.set(
        "/v1/chat/completions",
        Route::Sse(stream_of(&format!(
            "<think>hmm</think>\n```json\n{RESULT}\n```"
        ))),
    );
    let service = connected(&f, "qwen2.5:3b").await;
    let (p, id, policy) = prepared(&service).await;
    let response = service.dispatch(p).await.unwrap();
    assert!(response.validate(&id, &policy, &NoCapabilities).is_ok());
    let chats = f.bodies("/v1/chat/completions");
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0]["stream"], true);
    assert_eq!(chats[0]["stream_options"]["include_usage"], true);
    assert_eq!(chats[0]["keep_alive"], "30m");
    assert!(chats[0].get("ttl").is_none());
    assert_eq!(chats[0]["messages"][0]["role"], "system");
    assert_eq!(chats[0]["messages"][1]["role"], "user");
    assert_eq!(chats[0]["temperature"], 0);
}

#[tokio::test]
async fn ollama_prompt_cache_hits_that_report_few_tokens_are_not_mistaken_for_truncation() {
    let f = fixture(ollama_with_capabilities()).await;
    let mut cached = stream_of(RESULT);
    let at = cached.len() - 2;
    cached[at] = usage_event(40);
    f.set("/v1/chat/completions", Route::Sse(cached));
    let service = connected(&f, "qwen2.5:3b").await;
    let (p, id, policy) = prepared(&service).await;
    let response = service.dispatch(p).await.unwrap();
    assert!(response.validate(&id, &policy, &NoCapabilities).is_ok());
}

#[tokio::test]
async fn an_lm_studio_rewrite_carries_ttl_and_not_keep_alive() {
    let f = fixture(lm_studio_routes()).await;
    let service = connected(&f, "qwen2.5-3b-instruct").await;
    let (p, id, policy) = prepared(&service).await;
    // This server ignores `stream: true` and answers one JSON body; that still works.
    let response = service.dispatch(p).await.unwrap();
    assert!(response.validate(&id, &policy, &NoCapabilities).is_ok());
    let chats = f.bodies("/v1/chat/completions");
    assert_eq!(chats[0]["stream"], true);
    assert_eq!(chats[0]["ttl"], 1800);
    assert!(chats[0].get("keep_alive").is_none());
}

#[tokio::test]
async fn a_stream_that_ends_without_finishing_is_a_lost_connection_not_a_result() {
    let f = fixture(ollama_with_capabilities()).await;
    let mut cut = stream_of(RESULT);
    cut.truncate(3);
    f.set("/v1/chat/completions", Route::Sse(cut));
    let service = connected(&f, "qwen2.5:3b").await;
    let (p, _, _) = prepared(&service).await;
    assert!(matches!(
        service.dispatch(p).await,
        Err(EndpointError::ConnectionLost)
    ));
}

#[tokio::test]
async fn a_slow_first_token_is_waited_for_up_to_the_request_deadline() {
    let f = fixture(ollama_with_capabilities()).await;
    let guard = |millis| Guard {
        external: CancellationToken::new(),
        connection: CancellationToken::new(),
        deadline: Instant::now() + Duration::from_millis(millis),
    };
    let ask = |guard: Guard| {
        let (http, origin) = (transport::Http::new().unwrap(), f.origin.clone());
        async move {
            http.chat_completion(
                &origin,
                &json!({"model":"m","stream":true}),
                64 * 1024,
                Duration::from_millis(100),
                &guard,
            )
            .await
        }
    };
    // Silent for four idle limits while it reads the prompt, then it answers.
    f.set(
        "/v1/chat/completions",
        Route::SseAfter(Duration::from_millis(400), stream_of(RESULT)),
    );
    let reply = ask(guard(5_000)).await.unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], RESULT);

    // A model that never starts is still cut off, by the request deadline.
    f.set("/v1/chat/completions", Route::SseThenStall(vec![]));
    let started = std::time::Instant::now();
    assert_eq!(ask(guard(300)).await, Err(EndpointError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn a_stream_that_stalls_is_cut_off_by_the_idle_limit() {
    let f = fixture(ollama_with_capabilities()).await;
    f.set(
        "/v1/chat/completions",
        Route::SseThenStall(vec![event("{", None)]),
    );
    let http = transport::Http::new().unwrap();
    let guard = Guard {
        external: CancellationToken::new(),
        connection: CancellationToken::new(),
        deadline: Instant::now() + Duration::from_secs(5),
    };
    let started = std::time::Instant::now();
    let result = http
        .chat_completion(
            &f.origin,
            &json!({"model":"m","stream":true}),
            64 * 1024,
            Duration::from_millis(150),
            &guard,
        )
        .await;
    assert_eq!(result, Err(EndpointError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn a_streamed_error_event_is_a_failure() {
    let f = fixture(ollama_with_capabilities()).await;
    f.set(
        "/v1/chat/completions",
        Route::Sse(vec![format!(
            "data: {}\n\n",
            json!({"error":{"message":"boom"}})
        )]),
    );
    let service = connected(&f, "qwen2.5:3b").await;
    let (p, _, _) = prepared(&service).await;
    assert!(matches!(
        service.dispatch(p).await,
        Err(EndpointError::MalformedResponse)
    ));
}

#[tokio::test]
async fn warm_up_loads_an_ollama_model_with_keep_alive_and_collapses_repeats() {
    let f = fixture(ollama_with_capabilities()).await;
    let service = connected(&f, "qwen2.5:3b").await;
    assert!(matches!(
        service.warm_up(CancellationToken::new()).await,
        Ok(WarmUp::Loaded { .. })
    ));
    let loads = f.bodies("/api/chat");
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0]["model"], "qwen2.5:3b");
    assert_eq!(loads[0]["keep_alive"], "30m");
    assert_eq!(loads[0]["messages"], json!([]));
    assert_eq!(loads[0]["stream"], false);
    // A second key-down right after is covered by the first.
    assert_eq!(
        service.warm_up(CancellationToken::new()).await,
        Ok(WarmUp::Skipped)
    );
    assert_eq!(f.count("/api/chat"), 1);
    // No text was generated by a warm-up.
    assert_eq!(f.count("/v1/chat/completions"), 0);
}

#[tokio::test]
async fn warm_up_on_lm_studio_sends_one_tiny_request_with_ttl() {
    let f = fixture(lm_studio_routes()).await;
    let service = connected(&f, "qwen2.5-3b-instruct").await;
    service.warm_up(CancellationToken::new()).await.unwrap();
    let chats = f.bodies("/v1/chat/completions");
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0]["max_tokens"], 8);
    assert_eq!(chats[0]["ttl"], 1800);
}

#[tokio::test]
async fn a_failed_warm_up_does_not_block_the_next_one_and_needs_a_connection() {
    let f = fixture(ollama_with_capabilities()).await;
    let service = connected(&f, "qwen2.5:3b").await;
    f.set("/api/chat", Route::Status(500));
    assert!(service.warm_up(CancellationToken::new()).await.is_err());
    f.set("/api/chat", Route::Json(json!({"done":true})));
    assert!(matches!(
        service.warm_up(CancellationToken::new()).await,
        Ok(WarmUp::Loaded { .. })
    ));
    let none = LocalEndpointService::new().unwrap();
    assert_eq!(
        none.warm_up(CancellationToken::new()).await,
        Err(EndpointError::Disconnected)
    );
}

#[tokio::test]
async fn test_connection_makes_a_real_request_and_reports_the_latency() {
    let f = fixture(lm_studio_routes()).await;
    let service = connected(&f, "qwen2.5-3b-instruct").await;
    let report = service.test_connection(CancellationToken::new()).await;
    assert!(report.ok, "{report:?}");
    assert_eq!(report.provider, "LM Studio");
    assert_eq!(report.model, "qwen2.5-3b-instruct");
    assert_eq!(
        report.reported_model.as_deref(),
        Some("qwen2.5-3b-instruct")
    );
    assert_eq!(report.http_status, Some(200));
    assert!(report.message.contains("answered in"), "{}", report.message);
    let chats = f.bodies("/v1/chat/completions");
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0]["max_tokens"], 8);
    assert_eq!(chats[0]["stream"], false);
    assert_eq!(
        serde_json::to_value(&report).unwrap()["latencyMs"],
        json!(report.latency_ms)
    );
}

#[tokio::test]
async fn test_connection_reports_a_failing_server_as_a_failure_with_its_status() {
    let f = fixture(lm_studio_routes()).await;
    let service = connected(&f, "qwen2.5-3b-instruct").await;
    f.set("/v1/chat/completions", Route::Status(500));
    let report = service.test_connection(CancellationToken::new()).await;
    assert!(!report.ok);
    assert_eq!(report.http_status, Some(500));
    assert!(report.message.contains("HTTP 500"), "{}", report.message);
    let unconnected = LocalEndpointService::new().unwrap();
    let report = unconnected.test_connection(CancellationToken::new()).await;
    assert!(!report.ok);
}
