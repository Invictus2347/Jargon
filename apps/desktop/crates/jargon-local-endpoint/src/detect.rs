//! Finding Ollama and LM Studio on this Mac, what their models can do, keeping the
//! chosen model loaded, and a real one-request connection test.
//!
//! Everything here talks to loopback addresses through the same guarded client as
//! the rewrite path. Nothing here installs, downloads, starts or stops a server:
//! the host owns those, and only on the user's click.
use crate::openai::REQUEST_DEADLINE;
use crate::transport::{approved_origin, Guard, Http};
use crate::{CancellationToken, Connected, EndpointError, EndpointResult, LocalEndpointService};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{Duration, Instant as StdInstant};
use tokio::time::Instant;

/// How long a server keeps the model in memory after its last request.
pub const KEEP_ALIVE: &str = "30m";
const KEEP_ALIVE_SECONDS: u64 = 30 * 60;
/// Queries that only describe a server must not hold up a settings page.
const DESCRIBE_DEADLINE: Duration = Duration::from_secs(4);
/// At most this many models are asked what they can do.
const MAX_CAPABILITY_LOOKUPS: usize = 48;
/// A warm-up less than this long after the last one is skipped.
const WARM_INTERVAL: Duration = Duration::from_secs(20);

/// Which program answers on a loopback address. It decides which extra request
/// fields are meaningful, never where text is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerKind {
    Ollama,
    LmStudio,
    #[default]
    Other,
}

/// The two runtimes Jargon knows how to look for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Ollama,
    LmStudio,
}
impl Runtime {
    pub const ALL: [Runtime; 2] = [Runtime::Ollama, Runtime::LmStudio];
    pub fn name(self) -> &'static str {
        match self {
            Runtime::Ollama => "Ollama",
            Runtime::LmStudio => "LM Studio",
        }
    }
    /// The address a fresh install listens on.
    pub fn default_origin(self) -> &'static str {
        match self {
            Runtime::Ollama => "http://127.0.0.1:11434",
            Runtime::LmStudio => "http://127.0.0.1:1234",
        }
    }
    pub fn kind(self) -> ServerKind {
        match self {
            Runtime::Ollama => ServerKind::Ollama,
            Runtime::LmStudio => ServerKind::LmStudio,
        }
    }
    /// A small model that follows a JSON reply schema and answers quickly on
    /// Apple silicon: about 1.9 GB at 4-bit, no thinking preamble, 32k context.
    pub fn recommended_model(self) -> &'static str {
        match self {
            Runtime::Ollama => "qwen2.5:3b",
            Runtime::LmStudio => "qwen2.5-3b-instruct",
        }
    }
    /// The exact command the user can run to get the recommended model. Jargon
    /// never runs it: a download is the user's decision.
    pub fn pull_command(self) -> String {
        match self {
            Runtime::Ollama => format!("ollama pull {}", self.recommended_model()),
            Runtime::LmStudio => format!("lms get {}", self.recommended_model()),
        }
    }
    pub fn from_origin(origin: &str) -> Option<Self> {
        let origin = origin.trim_end_matches('/');
        Self::ALL
            .into_iter()
            .find(|runtime| runtime.default_origin() == origin)
    }
}

/// One chat model a server lists. Local servers are text-only rewriters, so no image
/// input is described.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModel {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerInfo {
    pub kind: ServerKind,
    pub models: Vec<LocalModel>,
}

/// Extra fields that keep the model loaded between dictations. Ollama calls it
/// `keep_alive`; LM Studio calls it `ttl` (seconds). Other servers get nothing.
pub(crate) fn kind_extras(kind: ServerKind, body: &mut Value) {
    match kind {
        ServerKind::Ollama => body["keep_alive"] = json!(KEEP_ALIVE),
        ServerKind::LmStudio => body["ttl"] = json!(KEEP_ALIVE_SECONDS),
        ServerKind::Other => {}
    }
}

fn describe_guard(cancel: CancellationToken) -> Guard {
    Guard {
        external: cancel,
        connection: CancellationToken::new(),
        deadline: Instant::now() + DESCRIBE_DEADLINE,
    }
}

impl Http {
    /// Ollama answers `/api/version` with `{"version": "..."}`; nothing else does.
    pub(crate) async fn is_ollama(&self, origin: &str, guard: &Guard) -> bool {
        self.json(origin, "/api/version", None, 4096, guard)
            .await
            .is_ok_and(|v| v.get("version").is_some_and(Value::is_string))
    }
    /// What a model can do, from Ollama's own `/api/show`.
    async fn ollama_capabilities(
        &self,
        origin: &str,
        model: &str,
        guard: &Guard,
    ) -> Option<Vec<String>> {
        let body = json!({"model": model});
        let reply = self
            .json(origin, "/api/show", Some(&body), 256 * 1024, guard)
            .await
            .ok()?;
        let list = reply.get("capabilities")?.as_array()?;
        Some(
            list.iter()
                .filter_map(|c| c.as_str().map(str::to_owned))
                .collect(),
        )
    }
    /// LM Studio's richer listing: each entry has a `type` of `llm`, `vlm` or `embeddings`.
    async fn lm_studio_types(&self, origin: &str, guard: &Guard) -> Option<Vec<(String, String)>> {
        let reply = self
            .json(origin, "/api/v0/models", None, 512 * 1024, guard)
            .await
            .ok()?;
        let entries = reply.get("data")?.as_array()?;
        Some(
            entries
                .iter()
                .filter_map(|entry| {
                    Some((
                        entry.get("id")?.as_str()?.to_owned(),
                        entry.get("type")?.as_str()?.to_owned(),
                    ))
                })
                .collect(),
        )
    }
}

impl LocalEndpointService {
    /// Asks one loopback server which program it is and which chat models it
    /// offers, leaving out the embedding models it reports. Touches no connection
    /// state. Errors only when the server cannot list models at all.
    pub async fn inspect(
        &self,
        origin: &str,
        cancel: CancellationToken,
    ) -> EndpointResult<ServerInfo> {
        let origin = approved_origin(origin)?;
        let guard = describe_guard(cancel);
        let entries = self.http.list_models(&origin, &guard).await?;
        let ids: Vec<String> = entries
            .iter()
            .filter_map(|entry| entry.get("id")?.as_str().map(str::to_owned))
            .collect();
        let kind = if self.http.is_ollama(&origin, &guard).await {
            ServerKind::Ollama
        } else if self.http.lm_studio_types(&origin, &guard).await.is_some() {
            ServerKind::LmStudio
        } else {
            ServerKind::Other
        };
        let models = match kind {
            ServerKind::Ollama => self.ollama_models(&origin, ids, &guard).await,
            ServerKind::LmStudio => {
                let types = self
                    .http
                    .lm_studio_types(&origin, &guard)
                    .await
                    .unwrap_or_default();
                ids.into_iter()
                    .filter_map(|id| {
                        let kind = types.iter().find(|(name, _)| *name == id).map(|(_, t)| t);
                        match kind.map(String::as_str) {
                            Some("embeddings") => None,
                            Some(_) => Some(LocalModel { id }),
                            None => name_can_chat(&id).then_some(LocalModel { id }),
                        }
                    })
                    .collect()
            }
            ServerKind::Other => ids
                .into_iter()
                .filter(|id| name_can_chat(id))
                .map(|id| LocalModel { id })
                .collect(),
        };
        Ok(ServerInfo { kind, models })
    }

    async fn ollama_models(
        &self,
        origin: &str,
        ids: Vec<String>,
        guard: &Guard,
    ) -> Vec<LocalModel> {
        let mut lookups = tokio::task::JoinSet::new();
        for (index, id) in ids.iter().take(MAX_CAPABILITY_LOOKUPS).enumerate() {
            let (http, origin, guard, id) = (
                self.http.clone(),
                origin.to_owned(),
                guard.clone(),
                id.clone(),
            );
            lookups.spawn(async move {
                let capabilities = http.ollama_capabilities(&origin, &id, &guard).await;
                (index, capabilities)
            });
        }
        let mut reported: Vec<Option<Vec<String>>> = vec![None; ids.len()];
        while let Some(done) = lookups.join_next().await {
            if let Ok((index, capabilities)) = done {
                reported[index] = capabilities;
            }
        }
        ids.into_iter()
            .zip(reported)
            .filter_map(|(id, capabilities)| match capabilities {
                // Embedding-only models list no `completion` capability.
                Some(list) if !list.iter().any(|c| c == "completion") => None,
                Some(_) => Some(LocalModel { id }),
                None => name_can_chat(&id).then_some(LocalModel { id }),
            })
            .collect()
    }

    /// Which program serves a connection. Best effort: anything unanswered is `Other`.
    pub(crate) async fn describe_server(
        &self,
        origin: &str,
        cancel: &CancellationToken,
    ) -> ServerKind {
        let guard = describe_guard(cancel.clone());
        if self.http.is_ollama(origin, &guard).await {
            return ServerKind::Ollama;
        }
        match self.http.lm_studio_types(origin, &guard).await {
            Some(_) => ServerKind::LmStudio,
            None => ServerKind::Other,
        }
    }

    /// Loads the connected model into memory and asks the server to keep it there,
    /// so the next rewrite does not pay for loading. Called when the route is
    /// chosen and when a Prompt or Command key goes down; calls closer together
    /// than a few seconds collapse into one. Never produces text.
    pub async fn warm_up(&self, cancel: CancellationToken) -> EndpointResult<WarmUp> {
        let (connection, connection_cancel) = {
            let mut state = self.state.lock().map_err(|_| EndpointError::Internal)?;
            let connection = state.connected.clone().ok_or(EndpointError::Disconnected)?;
            if state.warmed.is_some_and(|at| at.elapsed() < WARM_INTERVAL) {
                return Ok(WarmUp::Skipped);
            }
            state.warmed = Some(StdInstant::now());
            (connection, state.cancel.clone())
        };
        let guard = Guard {
            external: cancel,
            connection: connection_cancel,
            deadline: Instant::now() + REQUEST_DEADLINE,
        };
        let started = StdInstant::now();
        let result = match connection.kind {
            // An empty message list loads the model without generating anything.
            ServerKind::Ollama => {
                let body = json!({
                    "model": connection.profile.model,
                    "messages": [],
                    "stream": false,
                    "keep_alive": KEEP_ALIVE,
                });
                self.http
                    .json(
                        &connection.profile.origin,
                        "/api/chat",
                        Some(&body),
                        64 * 1024,
                        &guard,
                    )
                    .await
            }
            _ => {
                let mut body = tiny_chat(&connection.profile.model);
                kind_extras(connection.kind, &mut body);
                self.http
                    .json(
                        &connection.profile.origin,
                        "/v1/chat/completions",
                        Some(&body),
                        64 * 1024,
                        &guard,
                    )
                    .await
            }
        };
        if result.is_err() {
            // A failed warm-up must not suppress the next attempt.
            if let Ok(mut state) = self.state.lock() {
                state.warmed = None;
            }
        }
        result.map(|_| WarmUp::Loaded {
            millis: started.elapsed().as_millis() as u64,
        })
    }

    /// One minimal real chat request with the connected model, timed. The result
    /// is the server's actual answer or its actual failure.
    pub async fn test_connection(&self, cancel: CancellationToken) -> ConnectionTest {
        let connected: Option<(Connected, CancellationToken)> = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.connected.clone().map(|c| (c, s.cancel.clone())));
        let Some((connection, connection_cancel)) = connected else {
            return ConnectionTest::failure(
                "Local server",
                "",
                0,
                None,
                "Choose a local model first.".into(),
            );
        };
        let provider = match connection.kind {
            ServerKind::Ollama => "Ollama",
            ServerKind::LmStudio => "LM Studio",
            ServerKind::Other => "Local server",
        };
        let model = connection.profile.model.clone();
        let guard = Guard {
            external: cancel,
            connection: connection_cancel,
            deadline: Instant::now() + REQUEST_DEADLINE,
        };
        let mut body = tiny_chat(&model);
        kind_extras(connection.kind, &mut body);
        let started = StdInstant::now();
        let reply = self
            .http
            .json(
                &connection.profile.origin,
                "/v1/chat/completions",
                Some(&body),
                64 * 1024,
                &guard,
            )
            .await;
        let millis = started.elapsed().as_millis() as u64;
        match reply {
            Ok(value) if value.pointer("/choices/0/message").is_some() => {
                let reported = value
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                ConnectionTest {
                    ok: true,
                    provider: provider.into(),
                    model: model.clone(),
                    reported_model: reported,
                    latency_ms: millis,
                    http_status: Some(200),
                    message: format!(
                        "{provider} answered in {:.1} s with {model}.",
                        millis as f64 / 1000.0
                    ),
                }
            }
            Ok(_) => ConnectionTest::failure(
                provider,
                &model,
                millis,
                Some(200),
                format!("{provider} answered, but not in a form Jargon can read."),
            ),
            Err(error) => {
                let status = match error {
                    EndpointError::HttpStatus(code) => Some(code),
                    _ => None,
                };
                ConnectionTest::failure(provider, &model, millis, status, explain(&error, provider))
            }
        }
    }
}

/// What `warm_up` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmUp {
    /// A recent warm-up already covers this one.
    Skipped,
    Loaded {
        millis: u64,
    },
}

/// What "Test connection" reports; the shape the Settings button already reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    pub reported_model: Option<String>,
    pub latency_ms: u64,
    pub http_status: Option<u16>,
    pub message: String,
}
impl ConnectionTest {
    fn failure(
        provider: &str,
        model: &str,
        latency_ms: u64,
        http_status: Option<u16>,
        message: String,
    ) -> Self {
        Self {
            ok: false,
            provider: provider.into(),
            model: model.into(),
            reported_model: None,
            latency_ms,
            http_status,
            message,
        }
    }
}

fn explain(error: &EndpointError, provider: &str) -> String {
    match error {
        EndpointError::ServerUnavailable | EndpointError::ConnectionLost => {
            format!("Could not reach {provider}. Check that it is still running.")
        }
        EndpointError::Timeout => format!(
            "{provider} did not answer within {} seconds. The model may still be loading; try again.",
            REQUEST_DEADLINE.as_secs()
        ),
        EndpointError::UnsupportedProtocol => format!(
            "{provider} did not accept the request. Check that the model is still installed."
        ),
        EndpointError::HttpStatus(code) => {
            format!("{provider} refused the request (HTTP {code}).")
        }
        EndpointError::Cancelled => "The test was cancelled.".into(),
        _ => format!("{provider} answered with something Jargon could not use."),
    }
}

fn tiny_chat(model: &str) -> Value {
    json!({
        "model": model,
        "messages": [{"role": "user", "content": "Reply with the single word: ready"}],
        "temperature": 0,
        "max_tokens": 8,
        "stream": false,
    })
}

/// Embedding models are listed beside chat models; they cannot rewrite.
fn name_can_chat(id: &str) -> bool {
    !id.to_ascii_lowercase().contains("embed")
}
