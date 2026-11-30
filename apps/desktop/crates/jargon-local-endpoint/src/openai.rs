//! OpenAI-compatible loopback mode (Ollama, LM Studio, llama.cpp's `/v1`).
//!
//! The same guards as the llama.cpp mode apply: loopback-only origin, bounded
//! bodies, an absolute deadline, cancellation, and the core's strict result
//! validation. What differs is the budget. These servers do not expose their
//! tokenizer or loaded context size, so input is bounded by a conservative
//! character count against an assumed 4096-token context, the smallest default
//! either app ships. Nothing here sends credentials: these servers need none.
use crate::detect::{kind_extras, ServerKind};
use crate::transport::{approved_origin, Guard, Http};
use crate::{
    hash_json, CancellationToken, CaptureBudget, CapturedWire, Connected, ConnectionProfile,
    EndpointError, EndpointResult, LocalEndpointService, LocalPreparation, PreparedLocal,
    ProbeReceipt, TokenReceipt, SCHEMA_VERSION,
};
use jargon_compose::{Compilation, ComposeRequestV1, Identity, PolicyStamp, WireBudget};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

/// Context assumed for every OpenAI-compatible server. Ollama and LM Studio
/// both default to 4096 tokens and their OpenAI endpoints cannot change it.
pub(crate) const ASSUMED_CONTEXT_TOKENS: u32 = 4096;
/// The compiled policy and result schema alone take about 2400 tokens of the
/// assumed context, so a larger reply reserve would leave no room for text.
pub(crate) const MAX_OUTPUT_TOKENS: u32 = 1536;
/// Tokens are over-counted: one per 3 bytes of everything sent, plus a flat
/// allowance for the server's chat template.
const BYTES_PER_TOKEN: usize = 3;
const TEMPLATE_ALLOWANCE_TOKENS: usize = 64;
/// If the server reports it evaluated fewer prompt tokens than one per this
/// many bytes, it cut the prompt to fit a smaller context than assumed.
const MAX_BYTES_PER_TOKEN: usize = 8;
const MAX_BODY: usize = 256 * 1024;
const MAX_MODELS: usize = 200;
const MAX_REPLY_BYTES: usize = 16 * 1024;
/// A streamed reply may carry a reasoning preamble that is stripped later.
pub(crate) const MAX_STREAM_CONTENT: usize = 64 * 1024;
const LISTING_DEADLINE: Duration = Duration::from_secs(4);
/// A whole rewrite (preflight probe, prompt, reply) must finish in this long.
/// Dictation is waiting on it, so a hung or swapped-out model fails
/// instead of leaving the pill spinning. The first rewrite after a model loads
/// reads the whole prompt uncached, measured at over 8 seconds on an 8B model
/// in LM Studio, so the bound leaves room for that.
pub(crate) const REQUEST_DEADLINE: Duration = Duration::from_secs(30);
/// The longest silence tolerated between streamed chunks once the reply has
/// begun. The wait for the first content is bounded by the request deadline
/// instead.
pub(crate) const STREAM_IDLE: Duration = Duration::from_secs(8);
const FRAMING: &str = "\n\nReturn exactly one JSON value conforming to this result schema:\n";

/// Conservative token estimate for the complete request.
pub(crate) fn estimate_tokens(policy: &str, data: &str, schema: &str) -> u32 {
    let bytes = policy.len() + FRAMING.len() + schema.len() + data.len();
    u32::try_from(bytes.div_ceil(BYTES_PER_TOKEN) + TEMPLATE_ALLOWANCE_TOKENS).unwrap_or(u32::MAX)
}

/// Captures the wire inputs while reporting the character-based estimate.
#[derive(Default)]
struct EstimateBudget(CaptureBudget);
impl WireBudget for EstimateBudget {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, tokenizer: &str) -> Option<u32> {
        self.0.count_tokens(policy, data, schema, tokenizer);
        Some(estimate_tokens(policy, data, schema))
    }
}

/// Model ids from a `/v1/models` body. Ollama answers `"data": null` when it has
/// no models, which is an empty list, not a protocol failure.
fn model_entries(body: &Value) -> EndpointResult<Vec<&Value>> {
    match body.get("data") {
        Some(Value::Null) => Ok(vec![]),
        Some(Value::Array(items)) if items.len() <= MAX_MODELS => Ok(items.iter().collect()),
        _ => Err(EndpointError::UnsupportedProtocol),
    }
}
fn model_id(entry: &Value) -> EndpointResult<&str> {
    entry
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        .ok_or(EndpointError::UnsupportedProtocol)
}
/// Embedding models are listed beside chat models; they cannot rewrite.
fn can_chat(id: &str) -> bool {
    !id.to_ascii_lowercase().contains("embed")
}
/// Reasoning models that put their thinking inline lead with a `<think>` block.
fn strip_reasoning(content: &str) -> &str {
    let trimmed = content.trim_start();
    match trimmed
        .strip_prefix("<think>")
        .and_then(|rest| rest.split_once("</think>"))
    {
        Some((_, answer)) => answer,
        None => trimmed,
    }
}
fn strip_fence(content: &str) -> &str {
    let content = strip_reasoning(content);
    let trimmed = content.trim();
    trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|rest| rest.trim().strip_suffix("```"))
        .map_or(trimmed, str::trim)
}

impl Http {
    pub(crate) async fn list_models(
        &self,
        origin: &str,
        guard: &Guard,
    ) -> EndpointResult<Vec<Value>> {
        let body = self
            .json(origin, "/v1/models", None, 64 * 1024, guard)
            .await?;
        Ok(model_entries(&body)?.into_iter().cloned().collect())
    }
    pub(crate) async fn probe_openai(
        &self,
        profile: &ConnectionProfile,
        guard: &Guard,
    ) -> EndpointResult<ProbeReceipt> {
        let entries = self.list_models(&profile.origin, guard).await?;
        let entry = entries
            .iter()
            .find(|e| model_id(e).is_ok_and(|id| id == profile.model))
            .ok_or(EndpointError::ModelChanged)?;
        let fingerprint = hash_json(&("openai-compatible-v1", &profile.model, entry))?;
        Ok(ProbeReceipt {
            schema_version: SCHEMA_VERSION,
            protocol: "openai-compatible-v1".into(),
            server_build: "openai-compatible".into(),
            model: profile.model.clone(),
            context_tokens: ASSUMED_CONTEXT_TOKENS,
            reported_context_tokens: 0,
            vocabulary_size: 0,
            template_digest: String::new(),
            fingerprint,
            protocol_qualified: true,
            semantic_status: "experimental".into(),
            model_identity_source: "self_reported_endpoint_metadata".into(),
        })
    }
    pub(crate) async fn complete_openai(
        &self,
        profile: &ConnectionProfile,
        kind: ServerKind,
        wire: &CapturedWire,
        guard: &Guard,
    ) -> EndpointResult<String> {
        let schema_text = wire.proposal_schema()?;
        let schema: Value =
            serde_json::from_str(&schema_text).map_err(|_| EndpointError::Internal)?;
        let system = format!("{}{FRAMING}{schema_text}", wire.policy);
        let mut body = json!({
            "model": profile.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": wire.data},
            ],
            "temperature": 0,
            "max_tokens": profile.output_tokens,
            "stream": true,
            "stream_options": {"include_usage": true},
        });
        // Keeps the model resident between dictations (Ollama `keep_alive`, LM Studio `ttl`).
        kind_extras(kind, &mut body);
        let mut structured = body.clone();
        structured["response_format"] = json!({
            "type": "json_schema",
            "json_schema": {"name": "jargon_result", "strict": true, "schema": schema},
        });
        // A server that cannot honour the schema says so with a client error; the
        // same request then goes once more as plain JSON, held to the same validator.
        let response = match self
            .chat_completion(&profile.origin, &structured, MAX_BODY, STREAM_IDLE, guard)
            .await
        {
            Err(EndpointError::HttpStatus(400 | 422 | 501)) => {
                self.chat_completion(&profile.origin, &body, MAX_BODY, STREAM_IDLE, guard)
                    .await?
            }
            other => other?,
        };
        reply_content(&response, system.len() + wire.data.len(), kind)
    }
}

/// `kind` matters for one check: Ollama reuses the cached prompt prefix and then
/// reports only the tokens it evaluated, so a short count is not a truncation there.
fn reply_content(response: &Value, sent_bytes: usize, kind: ServerKind) -> EndpointResult<String> {
    let choices = response
        .get("choices")
        .and_then(Value::as_array)
        .filter(|c| c.len() == 1)
        .ok_or(EndpointError::MalformedResponse)?;
    match choices[0].get("finish_reason").and_then(Value::as_str) {
        Some("stop") => {}
        Some("length") => return Err(EndpointError::TruncatedResponse),
        _ => return Err(EndpointError::MalformedResponse),
    }
    if let Some(prompt) = response
        .pointer("/usage/prompt_tokens")
        .and_then(Value::as_u64)
    {
        if prompt > u64::from(ASSUMED_CONTEXT_TOKENS)
            || (kind != ServerKind::Ollama && prompt < (sent_bytes / MAX_BYTES_PER_TOKEN) as u64)
        {
            return Err(EndpointError::UnsupportedContext);
        }
    }
    let content = choices[0]
        .pointer("/message/content")
        .and_then(Value::as_str)
        .ok_or(EndpointError::MalformedResponse)?;
    if content.len() > MAX_REPLY_BYTES {
        return Err(EndpointError::ResponseTooLarge);
    }
    let json = strip_fence(content);
    if !serde_json::from_str::<Value>(json).is_ok_and(|v| v.is_object()) {
        return Err(EndpointError::NotJson);
    }
    Ok(json.into())
}

impl LocalEndpointService {
    /// Chat-capable models a loopback OpenAI-compatible server lists. Touches no
    /// connection state; used to fill the one-click picker.
    pub async fn list_models(
        &self,
        origin: &str,
        cancel: CancellationToken,
    ) -> EndpointResult<Vec<String>> {
        let origin = approved_origin(origin)?;
        let guard = Guard {
            external: cancel,
            connection: CancellationToken::new(),
            deadline: Instant::now() + LISTING_DEADLINE,
        };
        let entries = self.http.list_models(&origin, &guard).await?;
        let mut ids = Vec::new();
        for entry in &entries {
            let id = model_id(entry)?;
            if can_chat(id) {
                ids.push(id.to_owned());
            }
        }
        Ok(ids)
    }

    pub(crate) async fn prepare_openai(
        &self,
        request: ComposeRequestV1,
        identity: &Identity,
        policy: &PolicyStamp,
        cancel: CancellationToken,
    ) -> EndpointResult<LocalPreparation> {
        let budget = EstimateBudget::default();
        let compiled = match jargon_compose::compile(request.clone(), identity, policy, &budget)
            .map_err(crate::compile_error)?
        {
            Compilation::Bypass { text, reason } => {
                return Ok(LocalPreparation::Bypass { text, reason })
            }
            Compilation::Prepared(v) => *v,
        };
        let wire = budget
            .0
            .wire
            .into_inner()
            .ok_or(EndpointError::UnsupportedProtocol)?;
        // The server's template would see these as control tokens, not text.
        if wire.data.contains("<|") && wire.data.contains("|>") {
            return Err(EndpointError::ReservedTokenSyntax);
        }
        let (connection, generation, connection_cancel): (Connected, _, _) = {
            let s = self.state.lock().map_err(|_| EndpointError::Internal)?;
            (
                s.connected.clone().ok_or(EndpointError::Disconnected)?,
                s.generation,
                s.cancel.clone(),
            )
        };
        if !connection.matches(&request.connection) {
            return Err(EndpointError::ModelChanged);
        }
        let guard = Guard {
            external: cancel,
            connection: connection_cancel,
            deadline: Instant::now() + REQUEST_DEADLINE,
        };
        let fresh = self.probe(&connection.profile, &guard).await?;
        if fresh.fingerprint != connection.probe.fingerprint {
            return Err(EndpointError::ModelChanged);
        }
        let receipt = TokenReceipt {
            input_tokens: estimate_tokens(&wire.policy, &wire.data, &wire.schema),
            reserved_output_tokens: connection.profile.output_tokens,
            context_tokens: connection.probe.context_tokens,
            profile_fingerprint: connection.probe.fingerprint.clone(),
        };
        guard.check()?;
        Ok(LocalPreparation::Prepared(Box::new(PreparedLocal {
            compiled,
            tokens: Vec::new(),
            wire,
            connection,
            generation,
            guard,
            receipt,
        })))
    }
}
