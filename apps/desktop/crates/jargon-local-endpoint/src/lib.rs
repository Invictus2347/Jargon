//! User-connected loopback-only llama.cpp or OpenAI-compatible (Ollama, LM Studio) transport. No remote fallback,
//! streaming drafts, model installation, capture, insertion or execution authority.
mod detect;
mod openai;
mod protocol;
mod transport;
pub use detect::{ConnectionTest, LocalModel, Runtime, ServerInfo, ServerKind, WarmUp, KEEP_ALIVE};
use jargon_compose::{
    Compilation, CompileError, Compiled, ComposeRequestV1, Connection, Identity, PolicyStamp,
    WireBudget,
};
pub use jargon_sync::CancellationToken;
pub use protocol::{ProbeReceipt, TokenReceipt};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, sync::Mutex, time::Duration};
use tokio::time::Instant;
use transport::{Guard, Http};
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum EndpointError {
    InvalidOrigin,
    InvalidInput,
    Disconnected,
    Cancelled,
    Timeout,
    ServerUnavailable,
    ConnectionLost,
    RedirectRejected,
    UnsupportedProtocol,
    UnsupportedEncoding,
    UnsupportedContext,
    ModelChanged,
    TokenizerChanged,
    ReservedTokenSyntax,
    RequestTooLarge,
    ResponseTooLarge,
    MalformedResponse,
    TruncatedResponse,
    TokenCountMismatch,
    /// The server answered with something other than the requested JSON object.
    NotJson,
    HttpStatus(u16),
    Compile(String),
    Internal,
}
impl std::fmt::Display for EndpointError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Local endpoint: {self:?}")
    }
}
impl std::error::Error for EndpointError {}
pub type EndpointResult<T> = Result<T, EndpointError>;
/// Which wire protocol a loopback server speaks. Profiles saved before this
/// field existed are llama.cpp profiles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// llama.cpp native endpoints with exact token accounting.
    #[default]
    LlamaCpp,
    /// `/v1/models` and `/v1/chat/completions`, as served by Ollama and LM Studio.
    #[serde(rename = "openai")]
    OpenAi,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConnectionProfile {
    pub profile_id: String,
    pub revision: u32,
    pub origin: String,
    pub model: String,
    pub output_tokens: u32,
    pub route_consent_reference: String,
    #[serde(default)]
    pub protocol: Protocol,
}
impl ConnectionProfile {
    pub fn validate(&self) -> EndpointResult<Self> {
        if uuid::Uuid::parse_str(&self.profile_id).is_err()
            || self.revision == 0
            || self.model.trim().is_empty()
            || self.model.len() > 256
            || self.model.chars().any(char::is_control)
            || !(1..=2048).contains(&self.output_tokens)
            || self.route_consent_reference.is_empty()
            || self.route_consent_reference.len() > 128
        {
            return Err(EndpointError::InvalidInput);
        }
        if self.protocol == Protocol::OpenAi && self.output_tokens > openai::MAX_OUTPUT_TOKENS {
            return Err(EndpointError::UnsupportedContext);
        }
        let mut approved = self.clone();
        approved.origin = transport::approved_origin(&self.origin)?;
        Ok(approved)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndpointSnapshot {
    pub schema_version: u32,
    pub generation: u64,
    pub probing: bool,
    pub profile: Option<ConnectionProfile>,
    pub probe: Option<ProbeReceipt>,
}
#[derive(Clone)]
struct Connected {
    profile: ConnectionProfile,
    probe: ProbeReceipt,
    /// Which program answered, found when the connection was made.
    kind: ServerKind,
}
struct State {
    generation: u64,
    probing: bool,
    connected: Option<Connected>,
    cancel: CancellationToken,
    /// When the model was last warmed, so key-downs in quick succession send one request.
    warmed: Option<std::time::Instant>,
}
pub struct LocalEndpointService {
    http: Http,
    state: Mutex<State>,
}
pub enum LocalPreparation {
    Bypass { text: String, reason: &'static str },
    Prepared(Box<PreparedLocal>),
}
/// Contains private user data. Deliberately not Debug/Serialize/Clone.
pub struct PreparedLocal {
    compiled: Compiled,
    tokens: Vec<u32>,
    wire: CapturedWire,
    connection: Connected,
    generation: u64,
    guard: Guard,
    receipt: TokenReceipt,
}
impl PreparedLocal {
    pub fn compiled(&self) -> &Compiled {
        &self.compiled
    }
    pub fn token_receipt(&self) -> &TokenReceipt {
        &self.receipt
    }
}
/// Strict domain validation must run against current native identity/policy.
/// The raw result remains private until the host calls validate, never a streamed fragment.
pub struct LocalResponse {
    compiled: Compiled,
    response_json: String,
    pub tokens: TokenReceipt,
    guard: Guard,
}
impl LocalResponse {
    /// Explicit diagnostic access only; this JSON has not passed domain validation. Never insert it.
    pub fn unvalidated_json(&self) -> &str {
        &self.response_json
    }
    pub fn validate(
        self,
        identity: &Identity,
        policy: &PolicyStamp,
        capabilities: &dyn jargon_compose::CapabilityValidator,
    ) -> EndpointResult<jargon_compose::Validated> {
        self.guard.check()?;
        jargon_compose::validate(
            &self.compiled,
            &self.response_json,
            identity,
            policy,
            capabilities,
        )
        .map_err(compile_error)
    }
}
impl LocalEndpointService {
    pub fn new() -> EndpointResult<Self> {
        Ok(Self {
            http: Http::new()?,
            state: Mutex::new(State {
                generation: 0,
                probing: false,
                connected: None,
                cancel: CancellationToken::new(),
                warmed: None,
            }),
        })
    }
    /// Native-only managed runtime transport. The path must be an existing owned socket
    /// in a canonical private directory; never accept a renderer-provided path.
    #[cfg(unix)]
    pub fn for_private_unix_socket(path: &std::path::Path) -> EndpointResult<Self> {
        let mut service = Self::new()?;
        service.http = Http::for_private_unix_socket(path)?;
        Ok(service)
    }
    pub fn snapshot(&self) -> EndpointResult<EndpointSnapshot> {
        let state = self.state.lock().map_err(|_| EndpointError::Internal)?;
        Ok(EndpointSnapshot {
            schema_version: SCHEMA_VERSION,
            generation: state.generation,
            probing: state.probing,
            profile: state.connected.as_ref().map(|c| c.profile.clone()),
            probe: state.connected.as_ref().map(|c| c.probe.clone()),
        })
    }
    pub fn disconnect(&self) -> EndpointResult<EndpointSnapshot> {
        {
            let mut s = self.state.lock().map_err(|_| EndpointError::Internal)?;
            s.cancel.cancel();
            s.generation = s.generation.wrapping_add(1);
            s.connected = None;
            s.probing = false;
            s.cancel = CancellationToken::new();
        }
        self.snapshot()
    }
    pub async fn connect(
        &self,
        profile: ConnectionProfile,
        cancel: CancellationToken,
    ) -> EndpointResult<EndpointSnapshot> {
        let profile = profile.validate()?;
        let (generation, connection_cancel) = {
            let mut s = self.state.lock().map_err(|_| EndpointError::Internal)?;
            s.cancel.cancel();
            s.generation = s.generation.wrapping_add(1);
            s.connected = None;
            s.probing = true;
            s.warmed = None;
            s.cancel = CancellationToken::new();
            (s.generation, s.cancel.clone())
        };
        let guard = Guard {
            external: cancel,
            connection: connection_cancel,
            deadline: Instant::now() + Duration::from_secs(10),
        };
        let result = self.probe(&profile, &guard).await;
        // Which program this is decides what later requests may carry. Unanswered stays `Other`.
        let kind = match (&result, profile.protocol) {
            (Ok(_), Protocol::OpenAi) => {
                self.describe_server(&profile.origin, &guard.external).await
            }
            _ => ServerKind::Other,
        };
        {
            let mut s = self.state.lock().map_err(|_| EndpointError::Internal)?;
            if s.generation != generation {
                return Err(EndpointError::Cancelled);
            }
            s.probing = false;
            match result {
                Ok(probe) => {
                    guard.check()?;
                    s.connected = Some(Connected {
                        profile,
                        probe,
                        kind,
                    });
                }
                Err(error) => return Err(error),
            }
        }
        self.snapshot()
    }
    async fn probe(
        &self,
        profile: &ConnectionProfile,
        guard: &Guard,
    ) -> EndpointResult<ProbeReceipt> {
        match profile.protocol {
            Protocol::LlamaCpp => self.http.probe(profile, guard).await,
            Protocol::OpenAi => self.http.probe_openai(profile, guard).await,
        }
    }
    pub fn connection(&self) -> EndpointResult<Connection> {
        let s = self.state.lock().map_err(|_| EndpointError::Internal)?;
        let c = s.connected.as_ref().ok_or(EndpointError::Disconnected)?;
        Ok(c.connection())
    }
    /// Two pure compiler passes: the first collects exact wire inputs and returns
    /// UnsupportedTokenizer internally; only the byte-equality-bound exact second pass succeeds.
    pub async fn prepare(
        &self,
        request: ComposeRequestV1,
        identity: &Identity,
        policy: &PolicyStamp,
        cancel: CancellationToken,
    ) -> EndpointResult<LocalPreparation> {
        let openai = self
            .state
            .lock()
            .map_err(|_| EndpointError::Internal)?
            .connected
            .as_ref()
            .is_some_and(|c| c.profile.protocol == Protocol::OpenAi);
        if openai {
            return self.prepare_openai(request, identity, policy, cancel).await;
        }
        let mut wire = match capture_wire(&request, identity, policy, 0)? {
            Ok(wire) => wire,
            Err((text, reason)) => return Ok(LocalPreparation::Bypass { text, reason }),
        };
        let (connection, generation, connection_cancel) = {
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
            deadline: Instant::now() + Duration::from_secs(30),
        };
        let fresh = self.probe(&connection.profile, &guard).await?;
        if fresh.fingerprint != connection.probe.fingerprint {
            return Err(EndpointError::ModelChanged);
        }
        // A Prompt role brief that does not fit is retried once with the
        // compiler's compact brief; each candidate is tokenized exactly.
        let mut skip = 0;
        let mut rejected = None;
        let (tokens, count, compiled) = loop {
            let tokens = self
                .http
                .frame_tokens(&connection.profile, &wire, &guard)
                .await?;
            if tokens
                .iter()
                .any(|token| *token >= connection.probe.vocabulary_size)
            {
                return Err(EndpointError::MalformedResponse);
            }
            let count =
                u32::try_from(tokens.len()).map_err(|_| EndpointError::UnsupportedContext)?;
            let exact = ExactBudget {
                wire: &wire,
                count,
                rejected: rejected.as_ref(),
            };
            match jargon_compose::compile(request.clone(), identity, policy, &exact) {
                Ok(Compilation::Prepared(v)) => break (tokens, count, *v),
                // The full brief did not fit; the compiler then asked for the
                // compact candidate, which has not been tokenized yet.
                Err(CompileError::Budget("model context") | CompileError::UnsupportedTokenizer)
                    if skip == 0 =>
                {
                    skip = 1;
                    let compact = match capture_wire(&request, identity, policy, skip) {
                        Ok(Ok(wire)) => wire,
                        // No compact form (custom role or non-Prompt): report the budget.
                        Err(error) => return Err(error),
                        Ok(Err(_)) => return Err(EndpointError::Internal),
                    };
                    rejected = Some(std::mem::replace(&mut wire, compact));
                }
                Err(error) => return Err(compile_error(error)),
                Ok(Compilation::Bypass { .. }) => return Err(EndpointError::Internal),
            }
        };
        let receipt = TokenReceipt {
            input_tokens: count,
            reserved_output_tokens: connection.profile.output_tokens,
            context_tokens: connection.probe.context_tokens,
            profile_fingerprint: connection.probe.fingerprint.clone(),
        };
        guard.check()?;
        Ok(LocalPreparation::Prepared(Box::new(PreparedLocal {
            compiled,
            tokens,
            wire,
            connection,
            generation,
            guard,
            receipt,
        })))
    }
    /// Consuming the prepared request prevents accidental redispatch. A retry
    /// requires a new native attempt identity and an explicit new prepare call.
    pub async fn dispatch(&self, prepared: PreparedLocal) -> EndpointResult<LocalResponse> {
        prepared.guard.check()?;
        {
            let s = self.state.lock().map_err(|_| EndpointError::Internal)?;
            if s.generation != prepared.generation
                || s.connected.is_none()
                || !s.cancel.same_token(&prepared.guard.connection)
            {
                return Err(EndpointError::Disconnected);
            }
        }
        let fresh = self
            .probe(&prepared.connection.profile, &prepared.guard)
            .await?;
        if fresh.fingerprint != prepared.connection.probe.fingerprint {
            return Err(EndpointError::ModelChanged);
        }
        let response_json = match prepared.connection.profile.protocol {
            Protocol::LlamaCpp => {
                self.http
                    .complete(
                        &prepared.connection.profile,
                        &prepared.tokens,
                        &prepared.wire.proposal_schema()?,
                        &prepared.guard,
                    )
                    .await?
            }
            Protocol::OpenAi => {
                self.http
                    .complete_openai(
                        &prepared.connection.profile,
                        prepared.connection.kind,
                        &prepared.wire,
                        &prepared.guard,
                    )
                    .await?
            }
        };
        let after = self
            .probe(&prepared.connection.profile, &prepared.guard)
            .await?;
        if after.fingerprint != prepared.connection.probe.fingerprint {
            return Err(EndpointError::ModelChanged);
        }
        prepared.guard.check()?;
        Ok(LocalResponse {
            compiled: prepared.compiled,
            response_json,
            tokens: prepared.receipt,
            guard: prepared.guard,
        })
    }
}
impl Connected {
    fn connection(&self) -> Connection {
        Connection {
            connection_profile_id: self.profile.profile_id.clone(),
            model_profile_revision: self.profile.revision,
            tokenizer_revision: self.probe.fingerprint.clone(),
            approved_origin: self.profile.origin.clone(),
            credential_reference: None,
            route_consent_reference: self.profile.route_consent_reference.clone(),
            context_tokens: self.probe.context_tokens,
            output_tokens: self.profile.output_tokens,
        }
    }
    fn matches(&self, c: &Connection) -> bool {
        let expected = self.connection();
        c.connection_profile_id == expected.connection_profile_id
            && c.model_profile_revision == expected.model_profile_revision
            && c.tokenizer_revision == expected.tokenizer_revision
            && c.approved_origin == expected.approved_origin
            && c.credential_reference.is_none()
            && c.route_consent_reference == expected.route_consent_reference
            && c.context_tokens == expected.context_tokens
            && c.output_tokens == expected.output_tokens
    }
}
#[derive(Clone)]
pub(crate) struct CapturedWire {
    policy: String,
    data: String,
    schema: String,
    tokenizer: String,
}
/// The first compiler pass: records the wire the compiler would count. With
/// `skip`, earlier candidates are answered as not fitting and the next is
/// recorded, so a compact fallback can be captured.
type Captured = Result<CapturedWire, (String, &'static str)>;
fn capture_wire(
    request: &ComposeRequestV1,
    identity: &Identity,
    policy: &PolicyStamp,
    skip: u32,
) -> EndpointResult<Captured> {
    let capture = CaptureBudget {
        skip: std::cell::Cell::new(skip),
        ..CaptureBudget::default()
    };
    match jargon_compose::compile(request.clone(), identity, policy, &capture) {
        Ok(Compilation::Bypass { text, reason }) => return Ok(Err((text, reason))),
        Err(CompileError::UnsupportedTokenizer) => {}
        Err(error) => return Err(compile_error(error)),
        Ok(Compilation::Prepared(_)) => return Err(EndpointError::Internal),
    }
    capture
        .wire
        .into_inner()
        .map(Ok)
        .ok_or(EndpointError::UnsupportedProtocol)
}
#[derive(Default)]
struct CaptureBudget {
    wire: RefCell<Option<CapturedWire>>,
    skip: std::cell::Cell<u32>,
}
impl WireBudget for CaptureBudget {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, tokenizer: &str) -> Option<u32> {
        if self.skip.get() > 0 {
            self.skip.set(self.skip.get() - 1);
            return Some(u32::MAX);
        }
        *self.wire.borrow_mut() = Some(CapturedWire {
            policy: policy.into(),
            data: data.into(),
            schema: schema.into(),
            tokenizer: tokenizer.into(),
        });
        None
    }
}
struct ExactBudget<'a> {
    wire: &'a CapturedWire,
    count: u32,
    rejected: Option<&'a CapturedWire>,
}
impl CapturedWire {
    /// The schema shown to and enforced on the model. llama.cpp tokenizes the
    /// prompt that carries it; the OpenAI-compatible estimate counted the longer
    /// complete schema, so it stays an upper bound.
    pub(crate) fn proposal_schema(&self) -> EndpointResult<String> {
        jargon_compose::proposal_schema(&self.schema).ok_or(EndpointError::Internal)
    }
    fn matches(&self, policy: &str, data: &str, schema: &str, tokenizer: &str) -> bool {
        policy == self.policy
            && data == self.data
            && schema == self.schema
            && tokenizer == self.tokenizer
    }
}
impl WireBudget for ExactBudget<'_> {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, tokenizer: &str) -> Option<u32> {
        (policy == self.wire.policy
            && data == self.wire.data
            && schema == self.wire.schema
            && tokenizer == self.wire.tokenizer)
            .then_some(self.count)
            .or_else(|| {
                // The full-brief wire already measured too large for this route.
                self.rejected
                    .is_some_and(|wire| wire.matches(policy, data, schema, tokenizer))
                    .then_some(u32::MAX)
            })
    }
}
fn compile_error(error: CompileError) -> EndpointError {
    EndpointError::Compile(error.to_string())
}
pub(crate) fn hash_json(value: &impl Serialize) -> EndpointResult<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).map_err(|_| EndpointError::Internal)?)
    ))
}

#[cfg(test)]
mod local_models_tests;
#[cfg(test)]
mod openai_tests;
#[cfg(test)]
mod tests;
