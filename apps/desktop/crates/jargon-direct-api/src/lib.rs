//! The API-key rewrite routes: OpenAI direct, OpenRouter's OpenAI-only route (which
//! `jargon-openrouter` wraps) and Anthropic, each a [`Protocol`] on one [`Service`]. Every
//! request is previewed and bound to the user's consent; no automatic retries, routing or tools.
pub mod anthropic;
mod connection_test;
mod credentials;
mod native_protocol;
mod protocol;
mod service;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod transport;
mod vision;
pub use connection_test::ConnectionTest;
pub use credentials::ApiKey;
pub use native_protocol::OpenAi;
pub use native_protocol::{
    verify_openrouter_image_metadata, verify_openrouter_metadata, OpenRouterProfile,
    RouteDisclosure, LEGACY_OPENROUTER_MODELS, OPENROUTER_METADATA_PATH, OPENROUTER_MODEL,
    OPENROUTER_ORIGIN,
};
use serde::Serialize;
pub use service::{
    ConsentGrant, CredentialOperation, DataClass, PayloadPreview, Preparation, Prepared, Profile,
    Protocol, Response, Service, Snapshot,
};
pub use vision::{
    image_token_upper_bound, validate_png, IMAGE_ESTIMATOR_REVISION, IMAGE_PREPROCESSING_REVISION,
    MAX_IMAGE_BYTES, MAX_IMAGE_WIRE_BYTES,
};
pub const ORIGIN: &str = "https://api.openai.com";
/// OpenAI's fast, low-cost general text model, chosen because dictation rewrites are short
/// and latency decides. It reasons by default and reasoning tokens count toward
/// `max_output_tokens`, so every request sets `reasoning.effort = "none"` (see
/// `protocol::body_for`). A reply may name a dated snapshot of this id, which
/// [`model_matches`] accepts; any other model is refused. The Settings "Test connection"
/// button checks the key, the model and this request shape in one real call.
pub const MODEL: &str = "gpt-6-luna";
/// True when a reply's `model` is the requested model or a dated snapshot of it
/// (`<id>-YYYYMMDD` or `<id>-YYYY-MM-DD`). A different model never matches.
pub fn model_matches(requested: &str, reported: &str) -> bool {
    if reported == requested {
        return true;
    }
    let Some(date) = reported
        .strip_prefix(requested)
        .and_then(|rest| rest.strip_prefix('-'))
    else {
        return false;
    };
    let bytes = date.as_bytes();
    match bytes.len() {
        8 => bytes.iter().all(u8::is_ascii_digit),
        10 => bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        }),
        _ => false,
    }
}
pub const PROFILE_REVISION: u32 = 1;
/// Deliberately lower than the provider's context window. Full-wire conservative estimator,
/// not billed tokens.
pub const CONTEXT_TOKENS: u32 = 131_072;
pub const OUTPUT_TOKENS: u32 = 2048;
pub const BUDGET_REVISION: &str = "openai-wire-bytes-plus8192-reasoning-none-v2";
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidProfile,
    IncompatiblePolicy,
    UnavailableModel,
    RoutingChanged,
    DisallowedProcessor,
    RouteUnverified,
    InvalidCredential,
    KeychainLockedOrDenied,
    KeychainUnavailable,
    UnsupportedPlatform,
    Disconnected,
    ConsentRequired,
    ConsentRevoked,
    PreviewMismatch,
    ExpiredPreview,
    Busy,
    Cancelled,
    Timeout,
    Authentication,
    QuotaExhausted,
    RateLimited,
    ProviderUnavailable,
    /// HTTP 529: the provider is temporarily overloaded.
    Overloaded,
    /// HTTP 400: the provider refused the request as invalid.
    InvalidRequest,
    /// HTTP 413, or a request longer than the model's context.
    InputTooLarge,
    RedirectRejected,
    ConnectionLost,
    MalformedResponse,
    ResponseTooLarge,
    Refused,
    TruncatedResponse,
    ModelMismatch,
    Compile,
    UnsupportedModality,
    State,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Error {
    pub code: ErrorCode,
    pub request_may_have_been_received: bool,
    pub usage_may_have_been_charged: bool,
}
impl Error {
    pub(crate) fn before(code: ErrorCode) -> Self {
        Self {
            code,
            request_may_have_been_received: false,
            usage_may_have_been_charged: false,
        }
    }
    pub(crate) fn after(code: ErrorCode) -> Self {
        Self {
            code,
            request_may_have_been_received: true,
            usage_may_have_been_charged: true,
        }
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Direct API: {:?}", self.code)
    }
}
impl std::error::Error for Error {}
pub type Result<T> = std::result::Result<T, Error>;
#[cfg(test)]
mod tests;
