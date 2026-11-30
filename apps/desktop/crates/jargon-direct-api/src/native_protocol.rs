use crate::{
    connection_test::NetFailure,
    protocol,
    service::{Protocol, Service},
    transport::{secret_header, Http},
    ApiKey, ConnectionTest, Error, ErrorCode, Profile, Result,
};
use jargon_compose::{Compiled, ImageEvidenceV2};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use zeroize::Zeroizing;
pub const OPENROUTER_ORIGIN: &str = "https://openrouter.ai";
/// The OpenAI model, through OpenRouter's OpenAI-only route. OpenRouter names the endpoint
/// after the dated snapshot it serves, which changes with snapshots, so the route check
/// compares through [`crate::model_matches`] instead of one date.
pub const OPENROUTER_MODEL: &str = "openai/gpt-6-luna";
/// Earlier OpenRouter route models. A saved profile naming one of these was the
/// only choice there was; it is read as [`OPENROUTER_MODEL`].
pub const LEGACY_OPENROUTER_MODELS: &[&str] =
    &["openai/gpt-4.1-mini-2025-04-14", "openai/gpt-4.1-mini"];
pub const OPENROUTER_BUDGET: &str = "openrouter-openai-wire-bytes-plus8192-reasoning-none-v2";
pub const OPENROUTER_METADATA_PATH: &str = "/api/v1/models/openai/gpt-6-luna/endpoints";
fn migrate_model_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<String, D::Error> {
    let id = String::deserialize(deserializer)?;
    Ok(if LEGACY_OPENROUTER_MODELS.contains(&id.as_str()) {
        OPENROUTER_MODEL.into()
    } else {
        id
    })
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenRouterProfile {
    #[serde(deserialize_with = "migrate_model_id")]
    pub model_id: String,
    pub downstream_provider: String,
    pub require_zdr: bool,
    pub exact_region: Option<String>,
}
impl OpenRouterProfile {
    pub fn openai_only() -> Self {
        Self {
            model_id: OPENROUTER_MODEL.into(),
            downstream_provider: "openai".into(),
            require_zdr: false,
            exact_region: None,
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.require_zdr || self.exact_region.is_some() {
            return Err(Error::before(ErrorCode::IncompatiblePolicy));
        }
        if self.model_id != OPENROUTER_MODEL {
            return Err(Error::before(ErrorCode::UnavailableModel));
        }
        if self.downstream_provider != "openai" {
            return Err(Error::before(ErrorCode::DisallowedProcessor));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteDisclosure {
    pub route_policy_revision: u32,
    pub intermediary: String,
    pub downstream_provider: String,
    pub provider_slug: String,
    pub canonical_model: String,
    pub allow_fallbacks: bool,
    pub data_collection: String,
    pub guaranteed_region: Option<String>,
    pub zero_retention_qualified: bool,
}
/// The OpenAI model, called directly or through OpenRouter's OpenAI-only route.
#[derive(Debug, Clone, Copy)]
pub enum OpenAi {
    Direct,
    OpenRouter,
}
impl OpenAi {
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Direct => "/v1/responses",
            Self::OpenRouter => "/api/v1/chat/completions",
        }
    }
}
impl crate::service::Sealed for OpenAi {}
impl Protocol for OpenAi {
    type State = ();
    type Shape = ();
    type Disclosure = Option<RouteDisclosure>;
    const SCOPE: &'static str = "direct";
    const CONTEXT_TOKENS: u32 = crate::CONTEXT_TOKENS;
    const IMAGE_SLACK: u32 = 512;
    fn origin(&self) -> &'static str {
        match self {
            Self::Direct => crate::ORIGIN,
            Self::OpenRouter => OPENROUTER_ORIGIN,
        }
    }
    fn model(&self, _: &()) -> &'static str {
        match self {
            Self::Direct => crate::MODEL,
            Self::OpenRouter => OPENROUTER_MODEL,
        }
    }
    fn budget_revision(&self) -> &'static str {
        match self {
            Self::Direct => crate::BUDGET_REVISION,
            Self::OpenRouter => OPENROUTER_BUDGET,
        }
    }
    fn disclosure(&self) -> Option<RouteDisclosure> {
        match self {
            Self::Direct => None,
            Self::OpenRouter => Some(RouteDisclosure {
                route_policy_revision: 1,
                intermediary: "OpenRouter".into(),
                downstream_provider: "OpenAI".into(),
                provider_slug: "openai".into(),
                canonical_model: OPENROUTER_MODEL.into(),
                allow_fallbacks: false,
                data_collection: "deny".into(),
                guaranteed_region: None,
                zero_retention_qualified: false,
            }),
        }
    }
    fn keychain_service(&self) -> &'static str {
        match self {
            Self::Direct => "com.jargon.desktop.providers.openai",
            Self::OpenRouter => "com.jargon.desktop.providers.openrouter",
        }
    }
    fn shape(&self, _: &()) {}
    fn validate_png(&self, image: &ImageEvidenceV2, png: &[u8]) -> Result<u32> {
        crate::vision::validate_png(image, png)
    }
    fn schema<'c>(&self, _: &(), compiled: &'c Compiled) -> &'c str {
        compiled.portable_result_schema()
    }
    fn image_bound_schema(compiled: &Compiled) -> &str {
        compiled.portable_result_schema()
    }
    fn body(&self, _: &(), policy: &str, data: &str, schema: &str) -> Result<Vec<u8>> {
        protocol::body_for(*self, policy, data, schema)
    }
    fn image_body(&self, _: &(), compiled: &Compiled, png: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        protocol::image_body_for(
            *self,
            compiled.policy(),
            compiled.payload(),
            compiled.portable_result_schema(),
            png,
        )
    }
    fn estimator_revision(&self) -> Option<&'static str> {
        Some(crate::IMAGE_ESTIMATOR_REVISION)
    }
    fn parse(&self, _: &(), raw: &[u8]) -> Result<(String, Option<u64>, Option<u64>)> {
        protocol::result_for(*self, raw)
    }
    fn authorize(
        &self,
        request: reqwest::RequestBuilder,
        key: &ApiKey,
    ) -> Result<reqwest::RequestBuilder> {
        Ok(request.header(
            reqwest::header::AUTHORIZATION,
            secret_header(&format!("Bearer {}", key.0.as_str()))?,
        ))
    }
    fn failure_code(&self, status: u16, body: &[u8]) -> ErrorCode {
        protocol::failure_code(*self, status, body)
    }
    fn test_body(&self, _: &()) -> Vec<u8> {
        crate::connection_test::test_body(*self)
    }
    fn evaluate(
        &self,
        _: &str,
        key: &str,
        outcome: std::result::Result<(u16, &[u8]), NetFailure>,
        latency_ms: u64,
    ) -> ConnectionTest {
        crate::connection_test::evaluate(*self, key, outcome, latency_ms)
    }
}
impl Service<OpenAi> {
    /// No remote request and no credential lookup. Host persists enabled/profile metadata separately.
    pub fn new(profile: Profile) -> Result<Self> {
        Self::route(profile, OpenAi::Direct)
    }
    pub fn for_openrouter(profile: Profile, route: OpenRouterProfile) -> Result<Self> {
        route.validate()?;
        Self::route(profile, OpenAi::OpenRouter)
    }
    fn route(profile: Profile, protocol: OpenAi) -> Result<Self> {
        let http = Http::new(
            format!("{}{}", protocol.origin(), protocol.path()),
            Duration::from_secs(30),
        )?;
        Self::with_keychain(profile.profile_id, profile.revision, protocol, (), http)
    }
    /// See [`Service::probe_connection`].
    pub async fn test_connection(&self) -> Result<ConnectionTest> {
        self.probe_connection().await
    }
}
/// Validates freshly fetched public route metadata; it grants no API credential or consent.
pub fn verify_openrouter_metadata(raw: &[u8]) -> Result<()> {
    if raw.len() > 128 * 1024 {
        return Err(Error::before(ErrorCode::ResponseTooLarge));
    }
    let v: serde_json::Value =
        serde_json::from_slice(raw).map_err(|_| Error::before(ErrorCode::RoutingChanged))?;
    let d = &v["data"];
    if !d["id"]
        .as_str()
        .is_some_and(|id| crate::model_matches(OPENROUTER_MODEL, id))
    {
        return Err(Error::before(ErrorCode::UnavailableModel));
    }
    let endpoints = d["endpoints"]
        .as_array()
        .ok_or_else(|| Error::before(ErrorCode::UnavailableModel))?;
    let selected: Vec<_> = endpoints.iter().filter(|e| e["tag"] == "openai").collect();
    if selected.len() != 1 {
        return Err(Error::before(ErrorCode::DisallowedProcessor));
    }
    let e = selected[0];
    if e["provider_name"] != "OpenAI"
        || !e["name"]
            .as_str()
            .and_then(|name| name.strip_prefix("OpenAI | "))
            .is_some_and(|slug| crate::model_matches(OPENROUTER_MODEL, slug))
        // Room for what Jargon sends and reserves is what matters; a provider raising its
        // limits is not a routing change.
        || e["context_length"]
            .as_u64()
            .is_none_or(|tokens| tokens < u64::from(crate::CONTEXT_TOKENS))
        || e["max_completion_tokens"]
            .as_u64()
            .is_none_or(|tokens| tokens < u64::from(crate::OUTPUT_TOKENS))
        || e["status"].as_u64() != Some(0)
    {
        return Err(Error::before(ErrorCode::RoutingChanged));
    }
    let params = e["supported_parameters"]
        .as_array()
        .ok_or_else(|| Error::before(ErrorCode::RoutingChanged))?;
    for required in [
        "max_tokens",
        "response_format",
        "structured_outputs",
        "reasoning",
    ] {
        if !params.iter().any(|v| v == required) {
            return Err(Error::before(ErrorCode::RoutingChanged));
        }
    }
    Ok(())
}

/// Image admission additionally requires explicit current input modalities. Text
/// route availability or a model's name never establishes image capability.
pub fn verify_openrouter_image_metadata(raw: &[u8]) -> Result<()> {
    verify_openrouter_metadata(raw)?;
    let value: serde_json::Value =
        serde_json::from_slice(raw).map_err(|_| Error::before(ErrorCode::RoutingChanged))?;
    let architecture = &value["data"]["architecture"];
    let inputs = architecture["input_modalities"]
        .as_array()
        .ok_or_else(|| Error::before(ErrorCode::UnsupportedModality))?;
    let outputs = architecture["output_modalities"]
        .as_array()
        .ok_or_else(|| Error::before(ErrorCode::UnsupportedModality))?;
    if !inputs.iter().any(|v| v == "text")
        || !inputs.iter().any(|v| v == "image")
        || !outputs.iter().any(|v| v == "text")
    {
        return Err(Error::before(ErrorCode::UnsupportedModality));
    }
    Ok(())
}
