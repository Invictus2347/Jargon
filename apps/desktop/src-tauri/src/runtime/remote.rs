//! One preview/send lifecycle for explicit remote routes.
use super::*;
use jargon_compose::{Compilation, Compiled, ComposeRequestV1, Connection, WireBudget};
use jargon_direct_api::anthropic::Anthropic;
use jargon_direct_api::{OpenAi, PayloadPreview, Prepared, Response, Service};
use jargon_openrouter::{OpenRouterService, PreparedOpenRouter};
use jargon_sync::CancellationToken;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

const CHATGPT_ROUTE: u8 = 5;
const CHATGPT_PREVIEW_LIFETIME: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub(super) struct ChatgptService {
    state: Arc<crate::chatgpt::ChatgptState>,
    route: Arc<AtomicU8>,
}

pub(super) struct PreparedChatgpt {
    compiled: Compiled,
    input: serde_json::Value,
    preview: PayloadPreview,
    connection: Connection,
    cancel: CancellationToken,
    deadline: Instant,
}

pub(super) struct ChatgptResponse {
    compiled: Compiled,
    text: String,
    connection: Connection,
    cancel: CancellationToken,
    deadline: Instant,
    service: ChatgptService,
}

fn chatgpt_error(code: jargon_direct_api::ErrorCode, dispatched: bool) -> jargon_direct_api::Error {
    jargon_direct_api::Error {
        code,
        request_may_have_been_received: dispatched,
        usage_may_have_been_charged: dispatched,
    }
}

fn same_connection(left: &Connection, right: &Connection) -> bool {
    match (serde_json::to_value(left), serde_json::to_value(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn chatgpt_input(policy: &str, data: &str, schema: &str) -> serde_json::Value {
    serde_json::json!([
        {"role": "developer", "content": format!("{policy}\nReturn only a JSON object conforming to this result schema: {schema}")},
        {"role": "user", "content": data}
    ])
}

struct ChatgptImageBudget {
    image_tokens: u32,
}
impl WireBudget for ChatgptImageBudget {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, revision: &str) -> Option<u32> {
        ChatgptBudget
            .count_tokens(policy, data, schema, revision)?
            .checked_add(self.image_tokens)
    }
}

fn chatgpt_body(model: &str, input: &serde_json::Value) -> Option<String> {
    serde_json::to_string(&serde_json::json!({
        "model": model, "input": input, "store": false, "stream": true
    }))
    .ok()
    .filter(|body| body.len() <= 256 * 1024)
}

struct ChatgptBudget;
impl WireBudget for ChatgptBudget {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, revision: &str) -> Option<u32> {
        if revision != "chatgpt-plan-v1" {
            return None;
        }
        let input = chatgpt_input(policy, data, schema);
        let body = chatgpt_body("selected-model", &input)?;
        u32::try_from(body.len()).ok()?.checked_add(8192)
    }
}

impl ChatgptService {
    fn current(&self) -> bool {
        self.route.load(Ordering::Acquire) == CHATGPT_ROUTE
    }

    fn connection(&self) -> jargon_direct_api::Result<Connection> {
        if !self.current() {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::Disconnected,
                false,
            ));
        }
        self.state
            .plan_connection()
            .map_err(|failure| chatgpt_error(failure.code, false))
    }

    fn prepare(
        &self,
        request: &ComposeRequestV1,
        cancel: CancellationToken,
    ) -> jargon_direct_api::Result<Option<PreparedChatgpt>> {
        let connection = self.connection()?;
        if cancel.is_cancelled()
            || !same_connection(&request.connection, &connection)
            || request.policy.consent_revision != connection.model_profile_revision
        {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ConsentRevoked,
                false,
            ));
        }
        let compiled = match jargon_compose::compile(
            request.clone(),
            &request.identity,
            &request.policy,
            &ChatgptBudget,
        )
        .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?
        {
            Compilation::Prepared(compiled) => *compiled,
            Compilation::Bypass { .. } => return Ok(None),
        };
        let model = self
            .state
            .model()
            .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::UnavailableModel, false))?;
        let input = chatgpt_input(
            compiled.policy(),
            compiled.payload(),
            compiled.result_schema(),
        );
        let body = chatgpt_body(&model, &input)
            .ok_or_else(|| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        let input_bound = u32::try_from(body.len())
            .ok()
            .and_then(|bytes| bytes.checked_add(8192))
            .ok_or_else(|| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        if input_bound
            .checked_add(connection.output_tokens)
            .is_none_or(|total| total > connection.context_tokens)
        {
            return Err(chatgpt_error(jargon_direct_api::ErrorCode::Compile, false));
        }
        let preview = PayloadPreview {
            preview_id: uuid::Uuid::new_v4().to_string(),
            origin: connection.approved_origin.clone(),
            model,
            consent_revision: request.policy.consent_revision,
            included_classes: [
                jargon_direct_api::DataClass::Request,
                jargon_direct_api::DataClass::Preferences,
            ]
            .into_iter()
            .chain(
                (!request.definitions.is_empty())
                    .then_some(jargon_direct_api::DataClass::Definitions),
            )
            .chain((!request.evidence.is_empty()).then_some(jargon_direct_api::DataClass::Context))
            .chain(
                (!request.capabilities.is_empty())
                    .then_some(jargon_direct_api::DataClass::Capabilities),
            )
            .collect(),
            wire_bytes: body.len(),
            conservative_input_tokens: input_bound,
            reserved_output_tokens: connection.output_tokens,
            exact_json: body,
            image_metadata: None,
            image_token_count: None,
            metadata_only: false,
            route_disclosure: None,
        };
        Ok(Some(PreparedChatgpt {
            compiled,
            input,
            preview,
            connection,
            cancel,
            deadline: Instant::now() + CHATGPT_PREVIEW_LIFETIME,
        }))
    }

    /// One native screenshot beside the compiled request, only for a model the ChatGPT catalog
    /// lists with image input. The review shows metadata, never the pixels.
    fn prepare_image(
        &self,
        request: jargon_compose::ComposeRequestV2,
        png: zeroize::Zeroizing<Vec<u8>>,
        cancel: CancellationToken,
        deadline: Instant,
    ) -> jargon_direct_api::Result<Option<PreparedChatgpt>> {
        let connection = self.connection()?;
        let now = Instant::now();
        if cancel.is_cancelled()
            || !same_connection(&request.text.connection, &connection)
            || request.text.policy.consent_revision != connection.model_profile_revision
        {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ConsentRevoked,
                false,
            ));
        }
        if deadline <= now || deadline > now + Duration::from_secs(60) {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ExpiredPreview,
                false,
            ));
        }
        if self.state.selected_image_input() != Some(true) {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::UnsupportedModality,
                false,
            ));
        }
        let image = request.image_evidence.clone().ok_or_else(|| {
            chatgpt_error(jargon_direct_api::ErrorCode::UnsupportedModality, false)
        })?;
        let image_tokens = jargon_direct_api::validate_png(&image, &png)?;
        let identity = request.text.identity.clone();
        let policy = request.text.policy.clone();
        let evidence = !request.text.evidence.is_empty();
        let definitions = !request.text.definitions.is_empty();
        let budget = ChatgptImageBudget { image_tokens };
        let compiled = match jargon_compose::compile_v2(request, &identity, &policy, &budget)
            .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?
        {
            Compilation::Prepared(compiled) => *compiled,
            Compilation::Bypass { .. } => return Ok(None),
        };
        let model = self
            .state
            .model()
            .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::UnavailableModel, false))?;
        let input = crate::chatgpt::image_input(
            compiled.policy(),
            compiled.payload(),
            compiled.result_schema(),
            &png,
        );
        let wire = zeroize::Zeroizing::new(
            serde_json::to_vec(&serde_json::json!({
                "model": &model, "input": &input, "store": false, "stream": true
            }))
            .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?,
        );
        if wire.len() > jargon_direct_api::MAX_IMAGE_WIRE_BYTES {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::UnsupportedModality,
                false,
            ));
        }
        let text_bytes = chatgpt_body(
            &model,
            &chatgpt_input(
                compiled.policy(),
                compiled.payload(),
                compiled.result_schema(),
            ),
        )
        .map(|body| body.len())
        .ok_or_else(|| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        let input_bound = u32::try_from(text_bytes)
            .ok()
            .and_then(|bytes| bytes.checked_add(8192))
            .and_then(|bytes| bytes.checked_add(image_tokens))
            .ok_or_else(|| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        if input_bound
            .checked_add(connection.output_tokens)
            .is_none_or(|total| total > connection.context_tokens)
        {
            return Err(chatgpt_error(jargon_direct_api::ErrorCode::Compile, false));
        }
        let metadata = serde_json::to_string(&serde_json::json!({
            "preview_kind": "metadata_only_image_request",
            "image_bytes_omitted": true,
            "image": &image,
            "policy": compiled.policy(),
            "data": serde_json::from_str::<serde_json::Value>(compiled.payload())
                .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?,
            "model": &model,
            "origin": &connection.approved_origin,
        }))
        .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        let preview = PayloadPreview {
            preview_id: uuid::Uuid::new_v4().to_string(),
            origin: connection.approved_origin.clone(),
            model,
            consent_revision: policy.consent_revision,
            included_classes: [
                jargon_direct_api::DataClass::Request,
                jargon_direct_api::DataClass::Preferences,
                jargon_direct_api::DataClass::Image,
            ]
            .into_iter()
            .chain(definitions.then_some(jargon_direct_api::DataClass::Definitions))
            .chain(evidence.then_some(jargon_direct_api::DataClass::Context))
            .collect(),
            wire_bytes: wire.len(),
            conservative_input_tokens: input_bound,
            reserved_output_tokens: connection.output_tokens,
            exact_json: metadata,
            image_metadata: Some(image),
            image_token_count: Some(image_tokens),
            metadata_only: true,
            route_disclosure: None,
        };
        Ok(Some(PreparedChatgpt {
            compiled,
            input,
            preview,
            connection,
            cancel,
            deadline,
        }))
    }

    async fn dispatch(
        &self,
        prepared: PreparedChatgpt,
        preview_id: &str,
        before_send: impl FnOnce() -> bool,
    ) -> jargon_direct_api::Result<ChatgptResponse> {
        if prepared.preview.preview_id != preview_id {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::PreviewMismatch,
                false,
            ));
        }
        if Instant::now() >= prepared.deadline {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ExpiredPreview,
                false,
            ));
        }
        let connection = self.connection()?;
        if prepared.cancel.is_cancelled()
            || !same_connection(&connection, &prepared.connection)
            || self.state.model().ok().as_deref() != Some(prepared.preview.model.as_str())
        {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ConsentRevoked,
                false,
            ));
        }
        let guard = || {
            self.current()
                && !prepared.cancel.is_cancelled()
                && Instant::now() < prepared.deadline
                && self
                    .connection()
                    .is_ok_and(|current| same_connection(&current, &prepared.connection))
                && self.state.model().ok().as_deref() == Some(prepared.preview.model.as_str())
                && before_send()
        };
        let text = self
            .state
            .rewrite(&prepared.preview.model, prepared.input, guard)
            .await
            .map_err(|failure| {
                // Keep the provider's own words for the review and the pill.
                self.state.record_failure(Some(failure.message.clone()));
                chatgpt_error(failure.code, failure.sent)
            })?;
        self.state.record_failure(None);
        Ok(ChatgptResponse {
            compiled: prepared.compiled,
            text,
            connection: prepared.connection,
            cancel: prepared.cancel,
            deadline: prepared.deadline,
            service: self.clone(),
        })
    }
}

impl ChatgptResponse {
    fn validate(
        self,
        identity: &jargon_compose::Identity,
        policy: &jargon_compose::PolicyStamp,
        capabilities: &dyn jargon_compose::CapabilityValidator,
    ) -> jargon_direct_api::Result<jargon_compose::Validated> {
        if self.cancel.is_cancelled()
            || Instant::now() >= self.deadline
            || !self
                .service
                .connection()
                .is_ok_and(|current| same_connection(&current, &self.connection))
        {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ConsentRevoked,
                true,
            ));
        }
        jargon_compose::validate(&self.compiled, &self.text, identity, policy, capabilities)
            .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, true))
    }
}

/// Local CLI route (any adapter in `local_cli`): the user's own binary, run with a 90s limit.
#[derive(Clone)]
pub(super) struct CliService {
    provider: crate::local_cli::Provider,
    route: Arc<AtomicU8>,
    /// The tool's own words for the last failed request, for the hotkey's notice.
    failure: Arc<std::sync::Mutex<Option<String>>>,
}

pub(super) struct PreparedCli {
    compiled: Compiled,
    prompt: String,
    preview: PayloadPreview,
    connection: Connection,
    cancel: CancellationToken,
    deadline: Instant,
}

pub(super) struct CliResponse {
    compiled: Compiled,
    text: String,
    connection: Connection,
    cancel: CancellationToken,
    deadline: Instant,
    service: CliService,
}

fn cli_prompt(policy: &str, data: &str, schema: &str) -> String {
    format!(
        "{policy}\nReturn only a JSON object conforming to this result schema: {schema}\n\n{data}"
    )
}

struct CliBudget;
impl WireBudget for CliBudget {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, revision: &str) -> Option<u32> {
        if revision != "local-cli-v1" {
            return None;
        }
        u32::try_from(cli_prompt(policy, data, schema).len())
            .ok()?
            .checked_add(8192)
    }
}

impl CliService {
    /// Records the tool's message for `failure_detail` and types the failure.
    fn failed(&self, error: crate::local_cli::CliError) -> jargon_direct_api::Error {
        use crate::local_cli::CliError;
        use jargon_direct_api::ErrorCode as Code;
        self.record_failure(Some(error.message(self.provider)));
        let code = match error {
            CliError::Timeout => Code::Timeout,
            CliError::Cancelled => Code::Cancelled,
            CliError::NotFound => Code::Disconnected,
            CliError::NotSignedIn => Code::Authentication,
            CliError::Malformed => Code::MalformedResponse,
            CliError::RateLimited(_) => Code::RateLimited,
            _ => Code::ProviderUnavailable,
        };
        chatgpt_error(code, !matches!(error, CliError::NotFound))
    }

    fn record_failure(&self, message: Option<String>) {
        if let Ok(mut last) = self.failure.lock() {
            *last = message;
        }
    }

    fn take_failure(&self) -> Option<String> {
        self.failure.lock().ok().and_then(|mut last| last.take())
    }

    fn current(&self) -> bool {
        self.route.load(Ordering::Acquire) == self.provider.route_id()
    }

    fn connection(&self) -> jargon_direct_api::Result<Connection> {
        if !self.current() {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::Disconnected,
                false,
            ));
        }
        Ok(crate::local_cli::connection(self.provider))
    }

    fn prepare(
        &self,
        request: &ComposeRequestV1,
        cancel: CancellationToken,
    ) -> jargon_direct_api::Result<Option<PreparedCli>> {
        let connection = self.connection()?;
        if cancel.is_cancelled()
            || !same_connection(&request.connection, &connection)
            || request.policy.consent_revision != connection.model_profile_revision
        {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ConsentRevoked,
                false,
            ));
        }
        let compiled = match jargon_compose::compile(
            request.clone(),
            &request.identity,
            &request.policy,
            &CliBudget,
        )
        .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?
        {
            Compilation::Prepared(compiled) => *compiled,
            Compilation::Bypass { .. } => return Ok(None),
        };
        let prompt = cli_prompt(
            compiled.policy(),
            compiled.payload(),
            compiled.result_schema(),
        );
        let exact_json = serde_json::to_string(&serde_json::json!({
            "program": self.provider.binary(),
            "tools": self.provider.adapter().tools.label(),
            self.provider.prompt_channel(): prompt,
        }))
        .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        let input_bound = u32::try_from(prompt.len())
            .ok()
            .and_then(|bytes| bytes.checked_add(8192))
            .ok_or_else(|| chatgpt_error(jargon_direct_api::ErrorCode::Compile, false))?;
        if input_bound
            .checked_add(connection.output_tokens)
            .is_none_or(|total| total > connection.context_tokens)
        {
            return Err(chatgpt_error(jargon_direct_api::ErrorCode::Compile, false));
        }
        let preview = PayloadPreview {
            preview_id: uuid::Uuid::new_v4().to_string(),
            origin: connection.approved_origin.clone(),
            model: self.provider.label().into(),
            consent_revision: request.policy.consent_revision,
            included_classes: [
                jargon_direct_api::DataClass::Request,
                jargon_direct_api::DataClass::Preferences,
            ]
            .into_iter()
            .chain(
                (!request.definitions.is_empty())
                    .then_some(jargon_direct_api::DataClass::Definitions),
            )
            .chain((!request.evidence.is_empty()).then_some(jargon_direct_api::DataClass::Context))
            .chain(
                (!request.capabilities.is_empty())
                    .then_some(jargon_direct_api::DataClass::Capabilities),
            )
            .collect(),
            wire_bytes: exact_json.len(),
            conservative_input_tokens: input_bound,
            reserved_output_tokens: connection.output_tokens,
            exact_json,
            image_metadata: None,
            image_token_count: None,
            metadata_only: false,
            route_disclosure: None,
        };
        Ok(Some(PreparedCli {
            compiled,
            prompt,
            preview,
            connection,
            cancel,
            deadline: Instant::now() + CHATGPT_PREVIEW_LIFETIME,
        }))
    }

    async fn dispatch(
        &self,
        prepared: PreparedCli,
        preview_id: &str,
        before_send: impl FnOnce() -> bool,
    ) -> jargon_direct_api::Result<CliResponse> {
        use jargon_direct_api::ErrorCode as Code;
        if prepared.preview.preview_id != preview_id {
            return Err(chatgpt_error(Code::PreviewMismatch, false));
        }
        if Instant::now() >= prepared.deadline {
            return Err(chatgpt_error(Code::ExpiredPreview, false));
        }
        let connection = self.connection()?;
        if prepared.cancel.is_cancelled() || !same_connection(&connection, &prepared.connection) {
            return Err(chatgpt_error(Code::ConsentRevoked, false));
        }
        if !before_send() {
            return Err(chatgpt_error(Code::Cancelled, false));
        }
        let provider = self.provider;
        let prompt = prepared.prompt;
        let service = self.clone();
        let cancel = prepared.cancel.clone();
        let expected = prepared.connection.clone();
        let deadline = prepared.deadline;
        let text = tauri::async_runtime::spawn_blocking(move || {
            let guard = || {
                cancel.is_cancelled()
                    || !service
                        .connection()
                        .is_ok_and(|current| same_connection(&current, &expected))
            };
            crate::local_cli::rewrite_blocking(
                &crate::local_cli::Process,
                provider,
                &prompt,
                &guard,
            )
        })
        .await
        .map_err(|_| chatgpt_error(Code::ProviderUnavailable, true))?
        .map_err(|error| self.failed(error))?;
        Ok(CliResponse {
            compiled: prepared.compiled,
            text,
            connection: prepared.connection,
            cancel: prepared.cancel,
            deadline,
            service: self.clone(),
        })
    }
}

impl CliResponse {
    fn validate(
        self,
        identity: &jargon_compose::Identity,
        policy: &jargon_compose::PolicyStamp,
        capabilities: &dyn jargon_compose::CapabilityValidator,
    ) -> jargon_direct_api::Result<jargon_compose::Validated> {
        if self.cancel.is_cancelled()
            || Instant::now() >= self.deadline
            || !self
                .service
                .connection()
                .is_ok_and(|current| same_connection(&current, &self.connection))
        {
            return Err(chatgpt_error(
                jargon_direct_api::ErrorCode::ConsentRevoked,
                true,
            ));
        }
        jargon_compose::validate(&self.compiled, &self.text, identity, policy, capabilities)
            .map_err(|_| chatgpt_error(jargon_direct_api::ErrorCode::Compile, true))
    }
}

#[derive(Clone)]
pub(super) enum RemoteService {
    Direct(Service<OpenAi>),
    Router(OpenRouterService),
    Anthropic(Service<Anthropic>),
    Chatgpt(ChatgptService),
    Cli(CliService),
}
pub(super) enum PreparedRemote {
    Direct(Prepared<OpenAi>),
    Router(PreparedOpenRouter),
    Anthropic(Prepared<Anthropic>),
    Chatgpt(Box<PreparedChatgpt>),
    Cli(Box<PreparedCli>),
}
pub(super) enum RemoteResponse {
    Direct(Response<OpenAi>),
    Anthropic(Response<Anthropic>),
    Chatgpt(ChatgptResponse),
    Cli(CliResponse),
}
impl RemoteResponse {
    pub(super) fn validate(
        self,
        identity: &jargon_compose::Identity,
        policy: &jargon_compose::PolicyStamp,
        capabilities: &dyn jargon_compose::CapabilityValidator,
    ) -> jargon_direct_api::Result<jargon_compose::Validated> {
        match self {
            Self::Direct(response) => response.validate(identity, policy, capabilities),
            Self::Anthropic(response) => response.validate(identity, policy, capabilities),
            Self::Chatgpt(response) => response.validate(identity, policy, capabilities),
            Self::Cli(response) => response.validate(identity, policy, capabilities),
        }
    }
}
impl PreparedRemote {
    pub(super) fn preview(&self) -> PayloadPreview {
        match self {
            Self::Direct(prepared) => prepared.preview(),
            Self::Router(prepared) => prepared.preview(),
            Self::Anthropic(prepared) => prepared.preview(),
            Self::Chatgpt(prepared) => prepared.preview.clone(),
            Self::Cli(prepared) => prepared.preview.clone(),
        }
    }
}
impl RemoteService {
    /// The route's own words for its last failure, where it keeps them.
    pub(super) fn failure_detail(&self) -> Option<String> {
        match self {
            Self::Chatgpt(service) => service.state.take_failure(),
            Self::Cli(service) => service.take_failure(),
            _ => None,
        }
    }
    pub(super) fn current(&self, runtime: &Runtime) -> bool {
        match self {
            Self::Direct(_) => runtime.is_direct(),
            Self::Router(_) => runtime.is_router(),
            Self::Anthropic(_) => runtime.is_anthropic(),
            Self::Chatgpt(service) => service.current(),
            Self::Cli(service) => service.current(),
        }
    }
    pub(super) fn connection(&self) -> jargon_direct_api::Result<Connection> {
        match self {
            Self::Direct(service) => service.connection(),
            Self::Router(service) => service.connection(),
            Self::Anthropic(service) => service.connection(),
            Self::Chatgpt(service) => service.connection(),
            Self::Cli(service) => service.connection(),
        }
    }
    pub(super) async fn prepare(
        &self,
        request: &ComposeRequestV1,
        cancel: CancellationToken,
    ) -> jargon_direct_api::Result<Option<PreparedRemote>> {
        match self {
            Self::Direct(service) => match service.prepare(
                request.clone(),
                &request.identity,
                &request.policy,
                cancel,
            )? {
                jargon_direct_api::Preparation::Prepared(prepared) => {
                    Ok(Some(PreparedRemote::Direct(*prepared)))
                }
                jargon_direct_api::Preparation::Bypass { .. } => Ok(None),
            },
            Self::Router(service) => match service
                .prepare(request.clone(), &request.identity, &request.policy, cancel)
                .await?
            {
                jargon_openrouter::OpenRouterPreparation::Prepared(prepared) => {
                    Ok(Some(PreparedRemote::Router(*prepared)))
                }
                jargon_openrouter::OpenRouterPreparation::Bypass { .. } => Ok(None),
            },
            Self::Anthropic(service) => {
                service.learn_capabilities_for(request).await?;
                match service.prepare(
                    request.clone(),
                    &request.identity,
                    &request.policy,
                    cancel,
                )? {
                    jargon_direct_api::Preparation::Prepared(prepared) => {
                        Ok(Some(PreparedRemote::Anthropic(*prepared)))
                    }
                    jargon_direct_api::Preparation::Bypass { .. } => Ok(None),
                }
            }
            Self::Chatgpt(service) => service.prepare(request, cancel).map(|prepared| {
                prepared.map(|prepared| PreparedRemote::Chatgpt(Box::new(prepared)))
            }),
            Self::Cli(service) => service
                .prepare(request, cancel)
                .map(|prepared| prepared.map(|prepared| PreparedRemote::Cli(Box::new(prepared)))),
        }
    }
    pub(super) async fn prepare_image(
        &self,
        request: jargon_compose::ComposeRequestV2,
        png: zeroize::Zeroizing<Vec<u8>>,
        cancel: CancellationToken,
        deadline: Instant,
    ) -> jargon_direct_api::Result<Option<PreparedRemote>> {
        let identity = request.text.identity.clone();
        let policy = request.text.policy.clone();
        match self {
            Self::Direct(service) => {
                match service.prepare_image(request, png, &identity, &policy, cancel, deadline)? {
                    jargon_direct_api::Preparation::Prepared(p) => {
                        Ok(Some(PreparedRemote::Direct(*p)))
                    }
                    _ => Ok(None),
                }
            }
            Self::Router(service) => match service
                .prepare_image(request, png, &identity, &policy, cancel, deadline)
                .await?
            {
                jargon_openrouter::OpenRouterPreparation::Prepared(p) => {
                    Ok(Some(PreparedRemote::Router(*p)))
                }
                _ => Ok(None),
            },
            Self::Anthropic(service) => {
                service.learn_capabilities_for(&request.text).await?;
                match service.prepare_image(request, png, &identity, &policy, cancel, deadline)? {
                    jargon_direct_api::Preparation::Prepared(p) => {
                        Ok(Some(PreparedRemote::Anthropic(*p)))
                    }
                    _ => Ok(None),
                }
            }
            Self::Chatgpt(service) => {
                service
                    .prepare_image(request, png, cancel, deadline)
                    .map(|prepared| {
                        prepared.map(|prepared| PreparedRemote::Chatgpt(Box::new(prepared)))
                    })
            }
            // The user's own command-line tools take no image through this route.
            Self::Cli(_) => Err(chatgpt_error(
                jargon_direct_api::ErrorCode::UnsupportedModality,
                false,
            )),
        }
    }
    pub(super) async fn dispatch(
        &self,
        prepared: PreparedRemote,
        preview_id: &str,
        before_send: impl FnOnce() -> bool,
    ) -> jargon_direct_api::Result<RemoteResponse> {
        match (self, prepared) {
            (Self::Direct(service), PreparedRemote::Direct(prepared)) => service
                .dispatch_guarded(prepared, preview_id, before_send)
                .await
                .map(RemoteResponse::Direct),
            (Self::Router(service), PreparedRemote::Router(prepared)) => service
                .dispatch_guarded(prepared, preview_id, before_send)
                .await
                .map(RemoteResponse::Direct),
            (Self::Anthropic(service), PreparedRemote::Anthropic(prepared)) => service
                .dispatch_guarded(prepared, preview_id, before_send)
                .await
                .map(RemoteResponse::Anthropic),
            (Self::Chatgpt(service), PreparedRemote::Chatgpt(prepared)) => service
                .dispatch(*prepared, preview_id, before_send)
                .await
                .map(RemoteResponse::Chatgpt),
            (Self::Cli(service), PreparedRemote::Cli(prepared)) => service
                .dispatch(*prepared, preview_id, before_send)
                .await
                .map(RemoteResponse::Cli),
            _ => Err(jargon_direct_api::Error {
                code: jargon_direct_api::ErrorCode::Cancelled,
                request_may_have_been_received: false,
                usage_may_have_been_charged: false,
            }),
        }
    }
}
impl Runtime {
    /// 0 local, 1 bundled, 2 OpenAI key, 3 OpenRouter, 4 Anthropic key, 5 ChatGPT plan.
    pub(crate) fn rewrite_route_id(&self) -> u8 {
        self.rewrite_route.load(Ordering::Acquire)
    }

    pub(crate) fn is_cli(&self) -> bool {
        crate::local_cli::Provider::from_route(self.rewrite_route.load(Ordering::Acquire)).is_some()
    }

    pub(crate) fn cli_provider(&self) -> Option<crate::local_cli::Provider> {
        crate::local_cli::Provider::from_route(self.rewrite_route.load(Ordering::Acquire))
    }

    pub(crate) fn select_cli(
        &self,
        app: &tauri::AppHandle,
        provider: crate::local_cli::Provider,
    ) -> Result<(), String> {
        let reservation = self.reserve_maintenance()?;
        let settings = app.state::<crate::settings::SettingsState>();
        {
            let mut authority = self.authority()?;
            if authority.coordinator.snapshot().generation != reservation.generation() {
                return Err("Session changed.".into());
            }
            authority.composition.clear();
            authority.model_failure = None;
            authority.invalidate_screenshot();
            authority.invalidate_reply();
            authority.selection.clear();
            authority.window.clear();
            authority.invocation.revoke();
            authority.preparation.clear();
            self.rewrite_route.store(0, Ordering::Release);
            self.local_endpoint
                .disconnect()
                .map_err(|error| error.to_string())?;
            self.release_bundled()?;
            self.deactivate_direct(&settings)?;
            self.deactivate_router(&settings)?;
            crate::local_cli::bump_revision();
            self.rewrite_route
                .store(provider.route_id(), Ordering::Release);
            let route = self.rewrite_route.clone();
            let id = provider.route_id();
            crate::local_cli::warm_start(provider, move || route.load(Ordering::Acquire) == id);
        }
        self.publish_composition(app);
        self.publish_bundled(app);
        Ok(())
    }

    pub(crate) fn is_chatgpt(&self) -> bool {
        self.rewrite_route.load(Ordering::Acquire) == CHATGPT_ROUTE
    }

    pub(crate) async fn select_chatgpt_model(
        &self,
        app: &tauri::AppHandle,
        model: &str,
    ) -> Result<(), String> {
        // The catalog check may go to the network, so it runs before the reservation that
        // keeps a dictation from starting. The model is only taken once the session is held,
        // and only if the sign-in it was checked against is still the saved one.
        let offered = self.chatgpt.check_offered(model).await?;
        let reservation = self.reserve_maintenance()?;
        self.activate_chatgpt(app, reservation.generation(), offered)
    }

    fn activate_chatgpt(
        &self,
        app: &tauri::AppHandle,
        generation: u32,
        offered: crate::chatgpt::OfferedModel,
    ) -> Result<(), String> {
        let settings = app.state::<crate::settings::SettingsState>();
        {
            let mut authority = self.authority()?;
            if authority.coordinator.snapshot().generation != generation {
                return Err("Session changed.".into());
            }
            self.chatgpt.set_model(offered)?;
            self.chatgpt.connection()?;
            authority.composition.clear();
            authority.model_failure = None;
            authority.invalidate_screenshot();
            authority.invalidate_reply();
            authority.selection.clear();
            authority.window.clear();
            authority.invocation.revoke();
            authority.preparation.clear();
            self.rewrite_route.store(0, Ordering::Release);
            self.local_endpoint
                .disconnect()
                .map_err(|error| error.to_string())?;
            self.release_bundled()?;
            self.deactivate_direct(&settings)?;
            self.deactivate_router(&settings)?;
            // Stays selected, with this model, after a restart.
            super::route_persist::remember(&settings, CHATGPT_ROUTE, Some(&self.chatgpt.model()?))?;
            self.rewrite_route.store(CHATGPT_ROUTE, Ordering::Release);
        }
        self.publish_composition(app);
        self.publish_bundled(app);
        Ok(())
    }

    pub(crate) fn disconnect_chatgpt(&self, app: &tauri::AppHandle) -> Result<(), String> {
        super::route_persist::forget(
            &app.state::<crate::settings::SettingsState>(),
            CHATGPT_ROUTE,
        )?;
        if !self.is_chatgpt() {
            return Ok(());
        }
        // A rewrite already streaming does not watch the compose cancellation, so it is
        // stopped directly: plan usage ends now, not when the answer would have finished.
        self.chatgpt.abort_requests();
        {
            let mut authority = self.authority()?;
            authority.composition.clear();
            authority.model_failure = None;
            authority.invalidate_screenshot();
            authority.invalidate_reply();
            authority.selection.clear();
            authority.window.clear();
            authority.invocation.revoke();
            authority.preparation.clear();
            self.rewrite_route.store(0, Ordering::Release);
        }
        self.publish_composition(app);
        self.publish_bundled(app);
        Ok(())
    }

    /// Key-down: gets the selected rewriter ready while the user speaks, off the path after
    /// speech ends. A ChatGPT rewriter gets its token and model list; an API-key route
    /// (OpenAI, OpenRouter, Anthropic) gets its TLS and keep-alive connection opened by a
    /// bodyless request to the origin the user already approved for that route. Nothing is
    /// sent for a session that never rewrites (Plain, Literal), for a route that is not
    /// connected and consented, or for a bundled or command-line rewriter. A local model
    /// server (Ollama, LM Studio) is asked to load its model.
    pub(super) fn prewarm_rewriter(
        &self,
        app: &tauri::AppHandle,
        literal: bool,
        command: bool,
        mode_entry: Option<jargon_domain::session_entry::ModeEntry>,
    ) {
        if literal {
            return;
        }
        // The same effective mode the rewrite itself will use.
        let mut effective = app
            .state::<crate::settings::SettingsState>()
            .snapshot()
            .map(|settings| settings.preferences)
            .unwrap_or_default();
        if let Some(entry) = mode_entry {
            entry.apply_preferences(&mut effective);
        }
        if !(command || effective.mode == jargon_vault::Mode::Jargon) {
            return;
        }
        if self.rewrite_route_id() == 0 {
            // A connected local model server is asked to have its model loaded.
            self.warm_local();
        } else if self.is_chatgpt() {
            let chatgpt = self.chatgpt.clone();
            tauri::async_runtime::spawn(async move { chatgpt.prewarm().await });
        } else if self.is_direct() {
            if let Ok(service) = self.direct_service() {
                tauri::async_runtime::spawn(async move { service.prewarm().await });
            }
        } else if self.is_router() {
            if let Ok(service) = self.router_service() {
                tauri::async_runtime::spawn(async move { service.prewarm().await });
            }
        } else if self.is_anthropic() {
            if let Ok(service) = self.anthropic_service() {
                tauri::async_runtime::spawn(async move { service.prewarm().await });
            }
        }
    }
    pub(super) fn remote_service(&self) -> Result<RemoteService, String> {
        if self.is_router() {
            Ok(RemoteService::Router(self.router_service()?))
        } else if self.is_anthropic() {
            Ok(RemoteService::Anthropic(self.anthropic_service()?))
        } else if self.is_chatgpt() {
            Ok(RemoteService::Chatgpt(ChatgptService {
                state: self.chatgpt.clone(),
                route: self.rewrite_route.clone(),
            }))
        } else if let Some(provider) = self.cli_provider() {
            Ok(RemoteService::Cli(CliService {
                provider,
                route: self.rewrite_route.clone(),
                failure: Default::default(),
            }))
        } else if self.is_direct() {
            Ok(RemoteService::Direct(self.direct_service()?))
        } else {
            Err("Select a remote connection first.".into())
        }
    }
}

#[cfg(test)]
mod tests;
