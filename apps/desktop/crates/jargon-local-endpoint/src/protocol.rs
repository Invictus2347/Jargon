use crate::transport::{Guard, Http};
use crate::{hash_json, CapturedWire, ConnectionProfile, EndpointError, EndpointResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
const MAX_HTTP_JSON: usize = 256 * 1024;
const MAX_PROMPT_BYTES: usize = 128 * 1024;
const PROBE_TEXT: &str = "Jargon tokenizer probe v1: café Straße 42. <not-a-role>";
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeReceipt {
    pub schema_version: u32,
    pub protocol: String,
    pub server_build: String,
    pub model: String,
    pub context_tokens: u32,
    pub reported_context_tokens: u32,
    pub vocabulary_size: u32,
    pub template_digest: String,
    pub fingerprint: String,
    pub protocol_qualified: bool,
    pub semantic_status: String,
    pub model_identity_source: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenReceipt {
    pub input_tokens: u32,
    pub reserved_output_tokens: u32,
    pub context_tokens: u32,
    pub profile_fingerprint: String,
}
fn string<'a>(v: &'a Value, key: &str) -> EndpointResult<&'a str> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(EndpointError::UnsupportedProtocol)
}
impl Http {
    pub async fn probe(
        &self,
        profile: &ConnectionProfile,
        guard: &Guard,
    ) -> EndpointResult<ProbeReceipt> {
        let health = self
            .json(&profile.origin, "/health", None, 8192, guard)
            .await?;
        if health.get("status").and_then(Value::as_str) != Some("ok") {
            return Err(EndpointError::ServerUnavailable);
        }
        let props = self
            .json(&profile.origin, "/props", None, MAX_HTTP_JSON, guard)
            .await?;
        let models = self
            .json(&profile.origin, "/v1/models", None, 64 * 1024, guard)
            .await?;
        let entries = models
            .get("data")
            .and_then(Value::as_array)
            .ok_or(EndpointError::UnsupportedProtocol)?;
        if entries.len() != 1 || string(&entries[0], "id")? != profile.model {
            return Err(EndpointError::ModelChanged);
        }
        let build = string(&props, "build_info")?;
        let template = string(&props, "chat_template")?;
        let path = string(&props, "model_path")?;
        if build.len() > 256 || template.len() > 64 * 1024 || path.len() > 4096 {
            return Err(EndpointError::UnsupportedProtocol);
        }
        let n_ctx = props
            .pointer("/default_generation_settings/n_ctx")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(EndpointError::UnsupportedContext)?;
        let context = n_ctx.min(8192);
        if context < 256 || profile.output_tokens >= context {
            return Err(EndpointError::UnsupportedContext);
        }
        let vocab = entries[0]
            .pointer("/meta/n_vocab")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| (256..=2_000_000).contains(v))
            .ok_or(EndpointError::UnsupportedProtocol)?;
        if props
            .pointer("/chat_template_caps/supports_system_role")
            .and_then(Value::as_bool)
            != Some(true)
        {
            return Err(EndpointError::UnsupportedProtocol);
        }
        let messages = json!([{"role":"system","content":"Jargon protocol probe. Do not generate."},{"role":"user","content":PROBE_TEXT}]);
        let prompt = self.apply_template(profile, &messages, guard).await?;
        if !prompt.contains(PROBE_TEXT) {
            return Err(EndpointError::UnsupportedProtocol);
        }
        let tokens = self.tokenize(profile, &prompt, true, guard).await?;
        if tokens.iter().any(|t| *t >= vocab) {
            return Err(EndpointError::MalformedResponse);
        }
        let fingerprint = hash_json(&(
            build,
            path,
            template,
            n_ctx,
            vocab,
            &profile.model,
            &entries[0]["meta"],
            &props["chat_template_caps"],
            &prompt,
            &tokens,
        ))?;
        Ok(ProbeReceipt {
            schema_version: 1,
            protocol: "llama.cpp-exact-token-v1".into(),
            server_build: build.into(),
            model: profile.model.clone(),
            context_tokens: context,
            reported_context_tokens: n_ctx,
            vocabulary_size: vocab,
            template_digest: hash_json(&template)?,
            fingerprint,
            protocol_qualified: true,
            semantic_status: "experimental".into(),
            model_identity_source: "self_reported_endpoint_metadata".into(),
        })
    }
    async fn apply_template(
        &self,
        profile: &ConnectionProfile,
        messages: &Value,
        guard: &Guard,
    ) -> EndpointResult<String> {
        let response = self
            .json(
                &profile.origin,
                "/apply-template",
                Some(&json!({"messages":messages,"model":profile.model})),
                MAX_HTTP_JSON,
                guard,
            )
            .await?;
        let prompt = string(&response, "prompt")?;
        if prompt.len() > MAX_PROMPT_BYTES {
            return Err(EndpointError::RequestTooLarge);
        }
        Ok(prompt.into())
    }
    async fn tokenize(
        &self,
        profile: &ConnectionProfile,
        text: &str,
        parse_special: bool,
        guard: &Guard,
    ) -> EndpointResult<Vec<u32>> {
        let value=self.json(&profile.origin,"/tokenize",Some(&json!({"content":text,"add_special":false,"parse_special":parse_special,"with_pieces":false,"model":profile.model})),MAX_HTTP_JSON,guard).await?;
        let tokens: Vec<u32> = serde_json::from_value(
            value
                .get("tokens")
                .cloned()
                .ok_or(EndpointError::MalformedResponse)?,
        )
        .map_err(|_| EndpointError::MalformedResponse)?;
        if tokens.is_empty() || tokens.len() > 32768 {
            return Err(EndpointError::UnsupportedContext);
        }
        Ok(tokens)
    }
    pub async fn frame_tokens(
        &self,
        profile: &ConnectionProfile,
        wire: &CapturedWire,
        guard: &Guard,
    ) -> EndpointResult<Vec<u32>> {
        // Refuse tokenizer-level control tokens embedded in untrusted user/evidence JSON.
        // No lossy escaping or alternate prompt is silently substituted.
        let ordinary = self.tokenize(profile, &wire.data, false, guard).await?;
        let special = self.tokenize(profile, &wire.data, true, guard).await?;
        if ordinary != special {
            return Err(EndpointError::ReservedTokenSyntax);
        }
        let system = format!(
            "{}\n\nReturn exactly one JSON value conforming to this result schema:\n{}",
            wire.policy,
            wire.proposal_schema()?
        );
        let messages =
            json!([{"role":"system","content":system},{"role":"user","content":wire.data}]);
        let prompt = self.apply_template(profile, &messages, guard).await?;
        if prompt.matches(&system).count() != 1 || prompt.matches(&wire.data).count() != 1 {
            return Err(EndpointError::UnsupportedProtocol);
        }
        // Numeric IDs are dispatched unchanged; llama.cpp does not auto-add BOS for this shape.
        self.tokenize(profile, &prompt, true, guard).await
    }
    pub async fn complete(
        &self,
        profile: &ConnectionProfile,
        tokens: &[u32],
        schema: &str,
        guard: &Guard,
    ) -> EndpointResult<String> {
        let schema: Value = serde_json::from_str(schema).map_err(|_| EndpointError::Internal)?;
        let response=self.json(&profile.origin,"/completion",Some(&json!({"model":profile.model,"prompt":tokens,"n_predict":profile.output_tokens,"stream":false,"cache_prompt":false,"temperature":0.0,"seed":0,"json_schema":schema,"return_tokens":false})),MAX_HTTP_JSON,guard).await?;
        if response.get("model").and_then(Value::as_str) != Some(&profile.model) {
            return Err(EndpointError::ModelChanged);
        }
        if response.get("truncated").and_then(Value::as_bool) != Some(false)
            || response.get("stop_type").and_then(Value::as_str) == Some("limit")
        {
            return Err(EndpointError::TruncatedResponse);
        }
        if !matches!(
            response.get("stop_type").and_then(Value::as_str),
            Some("eos" | "word")
        ) {
            return Err(EndpointError::MalformedResponse);
        }
        if response.get("stop").and_then(Value::as_bool) != Some(true) {
            return Err(EndpointError::MalformedResponse);
        }
        if response.get("tokens_evaluated").and_then(Value::as_u64) != Some(tokens.len() as u64) {
            return Err(EndpointError::TokenCountMismatch);
        }
        let predicted = response
            .get("tokens_predicted")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0 && *n <= profile.output_tokens as u64)
            .ok_or(EndpointError::TokenCountMismatch)?;
        if tokens.len() as u64 + predicted > 8192 {
            return Err(EndpointError::UnsupportedContext);
        }
        let content = response
            .get("content")
            .and_then(Value::as_str)
            .ok_or(EndpointError::MalformedResponse)?;
        if content.len() > 16 * 1024 {
            return Err(EndpointError::ResponseTooLarge);
        }
        if content.is_empty() {
            return Err(EndpointError::MalformedResponse);
        }
        Ok(content.into())
    }
}
