//! Anthropic Messages: text, plus one native screenshot when the selected model reports image
//! input. The shared [`Service`] owns credentials, consent, previews and dispatch; this module
//! supplies the wire format, the account's model list and what each model accepts.
mod connection_test;
use crate::{
    connection_test::NetFailure,
    service::{bypasses, lock, Protocol, Service},
    transport::{secret_header, Http},
};
use crate::{
    ApiKey, ConnectionTest, Error, ErrorCode, Result, MAX_IMAGE_BYTES, MAX_IMAGE_WIRE_BYTES,
    OUTPUT_TOKENS,
};
use jargon_compose::{Compiled, ComposeRequestV1, ImageEvidenceV2};
use jargon_sync::CancellationToken;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

pub const ORIGIN: &str = "https://api.anthropic.com";
/// The model used until the user picks another from their own account's model list: the
/// fastest tier, because dictation rewrites are short and latency decides. An explicit pick is
/// stored and never follows this constant (see [`Profile::model`]).
pub const MODEL: &str = "claude-haiku-5-5";
pub const API_VERSION: &str = "2023-06-01";
pub const CONTEXT_TOKENS: u32 = 65_536;
pub const BUDGET_REVISION: &str = "anthropic-wire-bytes-plus8192-effort-v2";
const MAX_WIRE: usize = 64 * 1024;
/// Image tokens are about width * height / 750
/// (https://platform.claude.com/docs/en/build-with-claude/vision). Native captures are at most
/// 2048 px on an edge and 2 MP, so the provider never needs to resize; rounded up plus slack.
pub fn image_token_upper_bound(width: u32, height: u32) -> Option<u32> {
    if width == 0
        || height == 0
        || width > 2048
        || height > 2048
        || u64::from(width) * u64::from(height) > 2_000_000
    {
        return None;
    }
    (width.checked_mul(height)?.div_ceil(750)).checked_add(64)
}
/// What a model accepts, as the account's own Models API reports it (`capabilities` in
/// https://platform.claude.com/docs/en/api/models/list). `None` means the list did not say;
/// the request then leaves out image input and structured outputs, and still asks for low
/// effort (see [`body_parts`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelCapabilities {
    /// `capabilities.image_input.supported`
    pub image_input: Option<bool>,
    /// `capabilities.structured_outputs.supported`: the reply is constrained to the result
    /// schema with `output_config.format` instead of being asked for in the prompt.
    pub structured_outputs: Option<bool>,
    /// `capabilities.effort.low.supported`: the request may set `output_config.effort`.
    pub low_effort: Option<bool>,
}
impl ModelCapabilities {
    fn listed(entry: &Value) -> Self {
        let capabilities = &entry["capabilities"];
        Self {
            image_input: capabilities["image_input"]["supported"].as_bool(),
            structured_outputs: capabilities["structured_outputs"]["supported"].as_bool(),
            low_effort: capabilities["effort"]["low"]["supported"].as_bool(),
        }
    }
}
/// The default model's documented capabilities, used where the account's list does not say.
/// Any other model is unknown until the list (or a saved pick) reports it.
pub const DEFAULT_CAPABILITIES: ModelCapabilities = ModelCapabilities {
    image_input: Some(true),
    structured_outputs: Some(true),
    low_effort: Some(true),
};
/// Each model entry carries a capabilities object; allow a full page of them.
const MAX_LIST_RESPONSE: usize = 1024 * 1024;
/// Pages of the model list read before giving up; an account lists far fewer models.
const MAX_LIST_PAGES: usize = 10;
const LIST_TIMEOUT: Duration = Duration::from_secs(30);
/// The capability lookup on the way to a request holds that request up, so it is kept short.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub profile_id: String,
    pub revision: u32,
    /// The model the user chose. `None` means "whatever [`MODEL`] is now", so only profiles
    /// that never chose follow a change of default. An explicit pick is always stored as
    /// `Some`, even when it equals the current default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What the account's model list reported for `model` when it was chosen, so a relaunch
    /// knows it without asking Anthropic again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<ModelCapabilities>,
}
/// Model ids are sent in a JSON body and shown in the UI: keep them boring.
pub fn valid_model_id(id: &str) -> bool {
    (1..=80).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b':'))
}
/// One entry of the account's own model list (`GET /v1/models`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    pub id: String,
    pub display_name: String,
    /// "active" or "deprecated"; retired models are dropped.
    pub lifecycle: String,
    #[serde(flatten)]
    pub capabilities: ModelCapabilities,
}
/// One Models API page, and the id to continue after when `has_more` says there is more.
/// Retired models are dropped and ids that would not be safe to send are ignored.
fn parse_model_page(raw: &[u8]) -> Result<(Vec<ModelEntry>, Option<String>)> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    let data = value["data"]
        .as_array()
        .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?;
    let next = match value["has_more"].as_bool() {
        Some(true) => Some(
            value["last_id"]
                .as_str()
                .filter(|id| valid_model_id(id))
                .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?
                .to_owned(),
        ),
        _ => None,
    };
    let models = data
        .iter()
        .filter_map(|entry| {
            let id = entry["id"].as_str().filter(|id| valid_model_id(id))?;
            let lifecycle = entry["lifecycle"].as_str().unwrap_or("active");
            if lifecycle == "retired" {
                return None;
            }
            let name = entry["display_name"].as_str().unwrap_or(id);
            Some(ModelEntry {
                id: id.to_owned(),
                display_name: name.chars().take(80).collect(),
                lifecycle: lifecycle.to_owned(),
                capabilities: ModelCapabilities::listed(entry),
            })
        })
        .collect();
    Ok((models, next))
}

/// Told the picked model's capabilities whenever the account's list reports them.
type LearnedSink = Arc<dyn Fn(&str, ModelCapabilities) + Send + Sync>;
/// The Anthropic Messages protocol.
pub struct Anthropic {
    learned: Mutex<Option<LearnedSink>>,
}
/// The picked model and what is known about it.
pub struct Picked {
    model: String,
    /// Capabilities by model id, as the account's Models API (or a saved pick) reported them.
    reported: BTreeMap<String, ModelCapabilities>,
    /// The picked model's capabilities were already looked up on the way to a request, so a
    /// failed or empty answer is not asked again until the credential changes.
    lookup_spent: bool,
    /// Models that refused `output_config.effort` when nothing had reported whether they take
    /// it; later requests to them leave it out. Inferred, so never saved.
    effort_refused: BTreeSet<String>,
}
impl Picked {
    fn capabilities(&self) -> ModelCapabilities {
        let mut reported = self.reported.get(&self.model).copied().unwrap_or_default();
        if self.effort_refused.contains(&self.model) {
            reported.low_effort = Some(false);
        }
        if self.model != MODEL {
            return reported;
        }
        ModelCapabilities {
            image_input: reported.image_input.or(DEFAULT_CAPABILITIES.image_input),
            structured_outputs: reported
                .structured_outputs
                .or(DEFAULT_CAPABILITIES.structured_outputs),
            low_effort: reported.low_effort.or(DEFAULT_CAPABILITIES.low_effort),
        }
    }
}
/// The model and capabilities one request was shaped for.
pub struct Shape {
    model: String,
    capabilities: ModelCapabilities,
}
impl Shape {
    /// The reply is wrapped as `{"result": ...}` by `output_config.format`.
    fn structured(&self) -> bool {
        self.capabilities.structured_outputs == Some(true)
    }
}

impl crate::service::Sealed for Anthropic {}
impl Protocol for Anthropic {
    type State = Picked;
    type Shape = Shape;
    type Disclosure = ();
    const SCOPE: &'static str = "anthropic";
    const CONTEXT_TOKENS: u32 = CONTEXT_TOKENS;
    const IMAGE_SLACK: u32 = 0;
    fn origin(&self) -> &'static str {
        ORIGIN
    }
    fn model<'a>(&'a self, state: &'a Picked) -> &'a str {
        &state.model
    }
    fn budget_revision(&self) -> &'static str {
        BUDGET_REVISION
    }
    fn disclosure(&self) {}
    fn keychain_service(&self) -> &'static str {
        "com.jargon.desktop.providers.anthropic"
    }
    fn shape(&self, state: &Picked) -> Shape {
        Shape {
            model: state.model.clone(),
            capabilities: state.capabilities(),
        }
    }
    fn admit_image(&self, state: &Picked) -> Result<()> {
        if state.capabilities().image_input == Some(true) {
            Ok(())
        } else {
            Err(Error::before(ErrorCode::UnsupportedModality))
        }
    }
    fn validate_png(&self, image: &ImageEvidenceV2, png: &[u8]) -> Result<u32> {
        let tokens = image_token_upper_bound(image.width, image.height)
            .ok_or_else(|| Error::before(ErrorCode::UnsupportedModality))?;
        crate::vision::stripped_png(image, png)?;
        Ok(tokens)
    }
    fn schema<'c>(&self, shape: &Shape, compiled: &'c Compiled) -> &'c str {
        if shape.structured() {
            compiled.portable_result_schema()
        } else {
            compiled.result_schema()
        }
    }
    fn image_bound_schema(compiled: &Compiled) -> &str {
        compiled.result_schema()
    }
    fn body(&self, shape: &Shape, policy: &str, data: &str, schema: &str) -> Result<Vec<u8>> {
        body_parts(shape, policy, data, schema)
    }
    /// The image goes first, then the compiled request (Anthropic's guidance for
    /// image-then-text), as one base64 PNG block.
    fn image_body(
        &self,
        shape: &Shape,
        compiled: &Compiled,
        png: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>> {
        use base64::Engine;
        if png.len() > MAX_IMAGE_BYTES {
            return Err(Error::before(ErrorCode::UnsupportedModality));
        }
        let data = compiled.payload();
        let text = body_parts(shape, compiled.policy(), data, self.schema(shape, compiled))?;
        let mut value: Value =
            serde_json::from_slice(&text).map_err(|_| Error::before(ErrorCode::Compile))?;
        let encoded = Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(png));
        value["messages"] = json!([{ "role": "user", "content": [
            { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": encoded.as_str() } },
            { "type": "text", "text": data },
        ]}]);
        let bytes = Zeroizing::new(
            serde_json::to_vec(&value).map_err(|_| Error::before(ErrorCode::Compile))?,
        );
        drop(value);
        if bytes.len() > MAX_IMAGE_WIRE_BYTES {
            return Err(Error::before(ErrorCode::UnsupportedModality));
        }
        Ok(bytes)
    }
    fn parse(&self, shape: &Shape, raw: &[u8]) -> Result<(String, Option<u64>, Option<u64>)> {
        parse_response(raw, &shape.model, shape.structured())
    }
    fn authorize(
        &self,
        request: reqwest::RequestBuilder,
        key: &ApiKey,
    ) -> Result<reqwest::RequestBuilder> {
        Ok(request
            .header("x-api-key", secret_header(&key.0)?)
            .header("anthropic-version", API_VERSION))
    }
    fn failure_code(&self, status: u16, body: &[u8]) -> ErrorCode {
        failure_code(status, body)
    }
    fn credential_changed(state: &mut Picked) {
        state.lookup_spent = false;
    }
    /// A 400 to an effort setting sent on a guess is recorded, so later requests to that
    /// model leave it out. The refused request is not resent with a different body: the
    /// approved preview is the exact request.
    fn request_failed(state: &mut Picked, shape: &Shape, error: &Error) {
        if shape.capabilities.low_effort.is_none() && error.code == ErrorCode::InvalidRequest {
            state.effort_refused.insert(shape.model.clone());
        }
    }
    fn test_body(&self, state: &Picked) -> Vec<u8> {
        connection_test::test_body(&state.model, state.capabilities())
    }
    fn evaluate(
        &self,
        model: &str,
        key: &str,
        outcome: std::result::Result<(u16, &[u8]), NetFailure>,
        latency_ms: u64,
    ) -> ConnectionTest {
        connection_test::evaluate(model, key, outcome, latency_ms)
    }
}

impl Service<Anthropic> {
    /// No remote request and no credential lookup. The host saves the profile separately.
    pub fn new(profile: Profile) -> Result<Self> {
        let http = Http::new(format!("{ORIGIN}/v1/messages"), Duration::from_secs(60))?;
        let (profile_id, revision, picked) = Self::picked(profile)?;
        Self::with_keychain(profile_id, revision, Self::protocol(), picked, http)
    }
    pub(crate) fn protocol() -> Anthropic {
        Anthropic {
            learned: Mutex::new(None),
        }
    }
    pub(crate) fn picked(profile: Profile) -> Result<(String, u32, Picked)> {
        let model = match &profile.model {
            Some(model) if valid_model_id(model) => model.clone(),
            Some(_) => return Err(Error::before(ErrorCode::InvalidProfile)),
            None => MODEL.to_owned(),
        };
        let reported = match (profile.model, profile.capabilities) {
            (Some(model), Some(capabilities)) => [(model, capabilities)].into(),
            _ => BTreeMap::new(),
        };
        Ok((
            profile.profile_id,
            profile.revision,
            Picked {
                model,
                reported,
                lookup_spent: false,
                effort_refused: BTreeSet::new(),
            },
        ))
    }
    /// Where the picked model's capabilities go whenever the account's list reports them, so
    /// the host can save them with the profile. Only list answers reach it, never a guess.
    pub fn on_capabilities_learned(
        &self,
        sink: impl Fn(&str, ModelCapabilities) + Send + Sync + 'static,
    ) -> Result<()> {
        *lock(&self.inner.protocol.learned)? = Some(Arc::new(sink));
        Ok(())
    }
    pub fn model(&self) -> Result<String> {
        Ok(lock(&self.inner.state)?.route.model.clone())
    }
    /// Switches the model. Consent was granted for one model, so it ends here and
    /// any prepared preview is invalidated; the caller re-grants.
    pub fn set_model(&self, model: &str) -> Result<()> {
        if !valid_model_id(model) {
            return Err(Error::before(ErrorCode::InvalidProfile));
        }
        let mut state = lock(&self.inner.state)?;
        if state.route.model == model {
            return Ok(());
        }
        state.invalidate();
        state.consent = None;
        state.route.model = model.to_owned();
        Ok(())
    }
    /// The models this account can call, from the account's own Models API: one authenticated
    /// GET per page, at most `MAX_LIST_PAGES`. Only on the user's request, with a stored key.
    pub async fn list_models(&self) -> Result<Vec<ModelEntry>> {
        let (models, complete) = self.read_models(MAX_LIST_PAGES, LIST_TIMEOUT).await?;
        if !complete {
            return Err(Error::before(ErrorCode::ResponseTooLarge));
        }
        Ok(models)
    }
    /// Reads up to `pages` pages of the model list, records every model's capabilities and tells
    /// the sink about the picked one. Returns the models and whether the list ended.
    async fn read_models(
        &self,
        pages: usize,
        timeout: Duration,
    ) -> Result<(Vec<ModelEntry>, bool)> {
        let (epoch, cancel) = {
            let state = lock(&self.inner.state)?;
            state.require_credential()?;
            (state.epoch, state.cancel.clone())
        };
        let key = self.key(epoch).await?;
        let mut models = Vec::new();
        let mut after = None;
        for _ in 0..pages {
            let bytes =
                get_models(&self.inner.http, &key, &cancel, after.as_deref(), timeout).await?;
            let (page, next) = parse_model_page(&bytes)?;
            models.extend(page);
            after = next;
            if after.is_none() {
                break;
            }
        }
        let picked = {
            let mut state = lock(&self.inner.state)?;
            if state.epoch != epoch {
                return Err(Error::before(ErrorCode::Cancelled));
            }
            for entry in &models {
                state
                    .route
                    .reported
                    .insert(entry.id.clone(), entry.capabilities);
            }
            let model = state.route.model.clone();
            models
                .iter()
                .find(|entry| entry.id == model)
                .map(|entry| (model, entry.capabilities))
        };
        if let Some((model, capabilities)) = picked {
            if let Some(sink) = lock(&self.inner.protocol.learned)?.clone() {
                sink(&model, capabilities);
            }
        }
        Ok((models, after.is_none()))
    }
    /// For a picked model whose capabilities nothing has reported (a pick saved before they were
    /// recorded), reads the first page of the account's model list once per launch or
    /// credential change, with a short timeout, so the request is shaped for it. Only called
    /// on the way to a request the user started; what the list reports reaches the sink. Any
    /// answer other than a local failure (Keychain, cancellation) spends the attempt and the
    /// request goes ahead with what is known.
    async fn ensure_capabilities(&self) -> Result<()> {
        {
            let state = lock(&self.inner.state)?;
            let picked = &state.route;
            if picked.model == MODEL
                || picked.reported.contains_key(&picked.model)
                || picked.lookup_spent
            {
                return Ok(());
            }
        }
        if let Err(error) = self.read_models(1, LOOKUP_TIMEOUT).await {
            if matches!(
                error.code,
                ErrorCode::Disconnected
                    | ErrorCode::Cancelled
                    | ErrorCode::KeychainLockedOrDenied
                    | ErrorCode::KeychainUnavailable
                    | ErrorCode::UnsupportedPlatform
                    | ErrorCode::State
            ) {
                return Err(error);
            }
        }
        lock(&self.inner.state)?.route.lookup_spent = true;
        Ok(())
    }
    /// On the way to a rewrite the user started: once consent lets requests reach Anthropic, a
    /// pick saved without capabilities learns them first. Dictation and literal text never ask.
    /// What is learned reaches the sink set by [`Self::on_capabilities_learned`].
    pub async fn learn_capabilities_for(&self, request: &ComposeRequestV1) -> Result<()> {
        if bypasses(request) || lock(&self.inner.state)?.consent.is_none() {
            return Ok(());
        }
        self.ensure_capabilities().await
    }
    /// What the selected model accepts: what the account's Models API (or the saved pick)
    /// reported for it, else the default model's documented capabilities, else unknown.
    pub fn capabilities(&self) -> Result<ModelCapabilities> {
        Ok(lock(&self.inner.state)?.route.capabilities())
    }
    /// What the account's list (or the saved pick) reported for the selected model, without
    /// documented defaults or guesses: the only capabilities worth saving with a profile.
    pub fn reported_capabilities(&self) -> Result<Option<ModelCapabilities>> {
        let state = lock(&self.inner.state)?;
        Ok(state.route.reported.get(&state.route.model).copied())
    }
    /// Whether the selected model takes image input; `None` when nothing reported it.
    pub fn image_input(&self) -> Option<bool> {
        self.capabilities().ok()?.image_input
    }
    /// The connection test with the model the user is connected with, its capabilities
    /// looked up first when nothing has reported them. See [`Service::probe_connection`].
    pub async fn test_connection(&self) -> Result<ConnectionTest> {
        self.ensure_capabilities().await?;
        self.probe_connection().await
    }
}

/// The result schema in the subset Anthropic's structured outputs accept
/// (https://platform.claude.com/docs/en/build-with-claude/structured-outputs): `$defs`
/// references, `anyOf` instead of `oneOf`, and no annotations or numeric bounds. The top level
/// must be an object, so the result is wrapped as `{"result": ...}`. The native validator
/// still checks the unwrapped result.
fn structured_schema(portable: &str) -> Result<Value> {
    /// Rewrites one schema node. The children of `properties` and `$defs` are names chosen by
    /// the schema, so only their values are schemas; `enum` and `const` hold data.
    fn normalize(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if let Some(definitions) = map.remove("definitions") {
                    map.insert("$defs".into(), definitions);
                }
                if let Some(Value::String(reference)) = map.get_mut("$ref") {
                    if let Some(name) = reference.strip_prefix("#/definitions/") {
                        *reference = format!("#/$defs/{name}");
                    }
                }
                for key in [
                    "$schema",
                    "title",
                    "default",
                    "format",
                    "minimum",
                    "maximum",
                    "exclusiveMinimum",
                    "exclusiveMaximum",
                    "multipleOf",
                    "minLength",
                    "maxLength",
                ] {
                    map.remove(key);
                }
                if let Some(one) = map.remove("oneOf") {
                    map.insert("anyOf".into(), one);
                }
                for (key, child) in map.iter_mut() {
                    match (key.as_str(), child) {
                        ("properties" | "$defs", Value::Object(named)) => {
                            named.values_mut().for_each(normalize)
                        }
                        ("enum" | "const", _) => {}
                        (_, child) => normalize(child),
                    }
                }
            }
            Value::Array(values) => values.iter_mut().for_each(normalize),
            _ => {}
        }
    }
    let mut schema: Value =
        serde_json::from_str(portable).map_err(|_| Error::before(ErrorCode::Compile))?;
    normalize(&mut schema);
    let defs = schema.as_object_mut().and_then(|map| map.remove("$defs"));
    let mut wrapper = json!({"type": "object", "properties": {"result": schema},
        "required": ["result"], "additionalProperties": false});
    if let Some(defs) = defs {
        wrapper["$defs"] = defs;
    }
    Ok(wrapper)
}
/// The Messages request body for one rewrite. The model is the one the user is connected
/// with, never a constant: the reply is checked against it too.
fn body_parts(shape: &Shape, policy: &str, data: &str, schema: &str) -> Result<Vec<u8>> {
    let mut value = json!({ "model": shape.model, "max_tokens": OUTPUT_TOKENS, "stream": false,
        "messages": [{ "role": "user", "content": data }] });
    let mut output_config = serde_json::Map::new();
    if shape.structured() {
        value["system"] = policy.into();
        output_config.insert(
            "format".into(),
            json!({"type": "json_schema", "schema": structured_schema(schema)?}),
        );
    } else {
        let schema: Value =
            serde_json::from_str(schema).map_err(|_| Error::before(ErrorCode::Compile))?;
        value["system"] = format!(
            "{policy}\nReturn only a JSON object conforming to this result schema: {schema}"
        )
        .into();
    }
    // Thinking counts toward max_tokens, and current models default to medium or high effort,
    // which could use the whole output budget. Some models refuse the effort setting with a 400
    // (https://platform.claude.com/docs/en/build-with-claude/effort), so it is sent unless the
    // model is known not to take it; see `Anthropic::request_failed`.
    if shape.capabilities.low_effort != Some(false) {
        output_config.insert("effort".into(), "low".into());
    }
    if !output_config.is_empty() {
        value["output_config"] = output_config.into();
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| Error::before(ErrorCode::Compile))?;
    if bytes.len() > MAX_WIRE {
        return Err(Error::before(ErrorCode::Compile));
    }
    Ok(bytes)
}
fn parse_response(
    raw: &[u8],
    model: &str,
    structured: bool,
) -> Result<(String, Option<u64>, Option<u64>)> {
    let value: Value =
        serde_json::from_slice(raw).map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    // Every Claude model id is a pinned snapshot, so the reply must name exactly the model
    // that was requested.
    if value["model"] != model {
        return Err(Error::after(ErrorCode::ModelMismatch));
    }
    if value["type"] != "message" || value["role"] != "assistant" {
        return Err(Error::after(ErrorCode::MalformedResponse));
    }
    match value["stop_reason"].as_str() {
        Some("end_turn") => {}
        Some("refusal") => return Err(Error::after(ErrorCode::Refused)),
        Some("max_tokens" | "model_context_window_exceeded" | "stop_sequence") => {
            return Err(Error::after(ErrorCode::TruncatedResponse))
        }
        _ => return Err(Error::after(ErrorCode::MalformedResponse)),
    }
    // A model that thinks may precede the answer with thinking blocks; those are not output.
    // Exactly one text block must remain.
    let content: Vec<&Value> = value["content"]
        .as_array()
        .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?
        .iter()
        .filter(|block| {
            !matches!(
                block["type"].as_str(),
                Some("thinking" | "redacted_thinking")
            )
        })
        .collect();
    if content.len() != 1 || content[0]["type"] != "text" {
        return Err(Error::after(ErrorCode::MalformedResponse));
    }
    let text = content[0]["text"]
        .as_str()
        .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?;
    if text.len() > 16 * 1024 {
        return Err(Error::after(ErrorCode::ResponseTooLarge));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wrapper {
        result: jargon_compose::ModelResultV1,
    }
    let result: jargon_compose::ModelResultV1 = if structured {
        serde_json::from_str::<Wrapper>(text)
            .map_err(|_| Error::after(ErrorCode::MalformedResponse))?
            .result
    } else {
        serde_json::from_str(text).map_err(|_| Error::after(ErrorCode::MalformedResponse))?
    };
    Ok((
        serde_json::to_string(&result).map_err(|_| Error::after(ErrorCode::MalformedResponse))?,
        value["usage"]["input_tokens"].as_u64(),
        value["usage"]["output_tokens"].as_u64(),
    ))
}
/// How Anthropic classified a failed request: its `error.type` where that is more specific than
/// the status (https://platform.claude.com/docs/en/api/errors), else the status.
fn failure_code(status: u16, body: &[u8]) -> ErrorCode {
    let kind = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| value["error"]["type"].as_str().map(str::to_owned));
    match (kind.as_deref(), status) {
        (Some("billing_error"), _) | (_, 402) => ErrorCode::QuotaExhausted,
        (Some("request_too_large"), _) | (_, 413) => ErrorCode::InputTooLarge,
        (Some("overloaded_error"), _) | (_, 529) => ErrorCode::Overloaded,
        (_, 400) => ErrorCode::InvalidRequest,
        (_, 401 | 403) => ErrorCode::Authentication,
        (_, 404) => ErrorCode::UnavailableModel,
        (_, 429) => ErrorCode::RateLimited,
        (_, 500..=599) => ErrorCode::ProviderUnavailable,
        _ => ErrorCode::MalformedResponse,
    }
}
/// `GET /v1/models` on the same origin as the messages URL.
async fn get_models(
    http: &Http,
    key: &ApiKey,
    cancel: &CancellationToken,
    after: Option<&str>,
    timeout: Duration,
) -> Result<Vec<u8>> {
    use reqwest::header;
    let (base, _) = http
        .url()
        .rsplit_once("/v1/messages")
        .ok_or_else(|| Error::before(ErrorCode::State))?;
    let mut query = vec![("limit", "100")];
    if let Some(after) = after {
        query.push(("after_id", after));
    }
    let request = http
        .client()
        .get(format!("{base}/v1/models"))
        .query(&query)
        .header("x-api-key", secret_header(&key.0)?)
        .header("anthropic-version", API_VERSION)
        .header(header::ACCEPT, "application/json")
        .header(header::ACCEPT_ENCODING, "identity");
    let work = async {
        let mut response = request.send().await.map_err(|error| {
            Error::before(if error.is_timeout() {
                ErrorCode::Timeout
            } else {
                ErrorCode::ConnectionLost
            })
        })?;
        let status = response.status().as_u16();
        if response.status().is_redirection() {
            return Err(Error::before(ErrorCode::RedirectRejected));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| Error::before(ErrorCode::ConnectionLost))?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_LIST_RESPONSE {
                return Err(Error::before(ErrorCode::ResponseTooLarge));
            }
            bytes.extend_from_slice(&chunk);
        }
        match status {
            200..=299 => Ok(bytes),
            _ => Err(Error::before(failure_code(status, &bytes))),
        }
    };
    tokio::select! { biased;
        _ = cancel.cancelled() => Err(Error::before(ErrorCode::Cancelled)),
        result = tokio::time::timeout(http.timeout().min(timeout), work) =>
            result.map_err(|_| Error::before(ErrorCode::Timeout))?,
    }
}

#[cfg(test)]
mod tests;
