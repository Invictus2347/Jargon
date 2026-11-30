use super::*;

/// The real catalog carries each model's full instructions, so it runs well past 256 KiB.
const MAX_CATALOG: usize = 8 * 1024 * 1024;
const MAX_EVENT: usize = 256 * 1024;
const MAX_TEXT: usize = 2 * 1024 * 1024;

/// The error text for a ChatGPT plan usage limit. OpenAI documents that "A
/// usage-limit error can arrive as `response.failed` with
/// `subscription_sharing_usage_limit_exceeded`" and
/// `subscription_sharing_usage_unavailable`, after streaming has started
/// (https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference).
/// The page does not say where in the event the code sits, so the whole event
/// is searched. Such a failure is `ErrorCode::RateLimited`, which the pane shows
/// with Manage usage.
const USAGE_LIMIT: &str = "ChatGPT usage limit reached.";
const USAGE_LIMIT_CODES: [&str; 2] = [
    "subscription_sharing_usage_limit_exceeded",
    "subscription_sharing_usage_unavailable",
];
/// Error codes (RFC 6750 §3.1 and their common spellings in a JSON body) that say the access
/// token itself was refused, so a new sign-in is what fixes it.
const TOKEN_ERROR_CODES: [&str; 4] = [
    "invalid_token",
    "insufficient_scope",
    "token_expired",
    "token_revoked",
];
/// A 403 for a sign-in whose scope the provider never stated: most likely plan use was not
/// granted to Jargon for this account.
const PLAN_NOT_GRANTED: &str =
    "ChatGPT did not allow plan use for this sign-in (HTTP 403). Jargon may not be approved for plan use on this account.";

/// How long a hotkey rewrite may wait on ChatGPT, counted from the start of the
/// call (token refresh, model check, request and stream together). It is below
/// the 45 s hotkey deadline in `runtime/composition.rs`, so the specific
/// "did not answer" reason is what the user sees, and the dictated text goes
/// out as plain text.
pub(crate) const TOTAL_BUDGET: Duration = Duration::from_secs(25);
/// How long the request may take to produce its first response bytes.
pub(crate) const FIRST_EVENT_BUDGET: Duration = Duration::from_secs(12);
/// A catalog fetched on key-down is reused for this long.
const CATALOG_TTL: Duration = Duration::from_secs(300);
/// Key-down refreshes a token that would expire within this window, so the
/// refresh round trip is never on the path after speech ends.
const PREWARM_MARGIN: u64 = 600;
const PREWARM_BUDGET: Duration = Duration::from_secs(10);
const MAX_ERROR_BODY: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    pub total: Duration,
    pub first_event: Duration,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            total: TOTAL_BUDGET,
            first_event: FIRST_EVENT_BUDGET,
        }
    }
}

/// A failed ChatGPT call. `sent` is true once the rewrite request left this Mac, so the
/// caller can say whether usage may have been charged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RewriteFailure {
    pub message: String,
    pub code: ErrorCode,
    pub sent: bool,
    pub http_status: Option<u16>,
}

impl RewriteFailure {
    fn new(message: impl Into<String>, code: ErrorCode, sent: bool) -> Self {
        Self {
            message: message.into(),
            code,
            sent,
            http_status: None,
        }
    }

    /// A failure before the request left this Mac.
    pub(super) fn before(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(message, code, false)
    }

    /// A failure in the stream of a request that was sent.
    fn in_stream(code: ErrorCode, message: impl Into<String>) -> Self {
        Self::new(message, code, true)
    }
}

impl From<ReadError> for RewriteFailure {
    fn from(error: ReadError) -> Self {
        let code = match error {
            ReadError::Locked => ErrorCode::KeychainLockedOrDenied,
            ReadError::Unreadable => ErrorCode::Authentication,
        };
        Self::before(code, error)
    }
}

fn clock() -> Result<u64, RewriteFailure> {
    now().map_err(|message| RewriteFailure::before(ErrorCode::State, message))
}

/// Records what a refused HTTP reply means for the sign-in: a refused token asks the user to
/// sign in again; any other 403 leaves the sign-in alone and its explanation in the status.
fn note_refusal(state: &ChatgptState, failure: &RewriteFailure) {
    if failure.http_status.is_none() {
        return;
    }
    match failure.code {
        ErrorCode::Authentication => state.needs_reauth.store(true, Ordering::Release),
        ErrorCode::Refused => state.set_refusal(Some(failure.message.clone())),
        _ => {}
    }
}

fn over_budget(budget: Duration, sent: bool) -> RewriteFailure {
    RewriteFailure::new(
        format!(
            "ChatGPT did not answer within {} seconds.",
            budget.as_secs().max(1)
        ),
        ErrorCode::Timeout,
        sent,
    )
}

/// The parts of a non-success HTTP reply that classify it.
struct ErrorReply {
    status: u16,
    www_authenticate: Option<String>,
    /// At most `MAX_ERROR_BODY` bytes; what could not be read is left out.
    body: Vec<u8>,
}

impl ErrorReply {
    async fn read(mut response: reqwest::Response) -> Self {
        let status = response.status().as_u16();
        let www_authenticate = response
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        while let Ok(Some(chunk)) = response.chunk().await {
            body.extend_from_slice(&chunk);
            if body.len() >= MAX_ERROR_BODY {
                body.truncate(MAX_ERROR_BODY);
                break;
            }
        }
        Self {
            status,
            www_authenticate,
            body,
        }
    }

    fn json_error(&self) -> Option<Value> {
        let value: Value = serde_json::from_slice(&self.body).ok()?;
        Some(value.get("error").cloned().unwrap_or(value))
    }

    /// The provider's own error text, if it sent any.
    fn provider_text(&self) -> Option<String> {
        let error = self.json_error()?;
        let clean: String = error
            .get("message")
            .and_then(Value::as_str)?
            .chars()
            .filter(|c| !c.is_control())
            .take(240)
            .collect();
        (!clean.trim().is_empty()).then_some(clean)
    }

    /// The reply says the access token itself was refused: in `WWW-Authenticate`
    /// (RFC 6750 §3) or as the error code in the body.
    fn refuses_token(&self) -> bool {
        let header = self.www_authenticate.as_deref().unwrap_or("");
        let in_header = TOKEN_ERROR_CODES[..2]
            .iter()
            .any(|code| header.contains(&format!("error=\"{code}\"")));
        let in_body = self.json_error().is_some_and(|error| {
            let code = error.get("code").unwrap_or(&error);
            code.as_str()
                .is_some_and(|code| TOKEN_ERROR_CODES.contains(&code))
        });
        in_header || in_body
    }
}

/// The error for a non-success HTTP reply, with the provider's own words. `scope_assumed`
/// says the sign-in reply never stated its scope.
fn http_failure(reply: &ErrorReply, scope_assumed: bool) -> RewriteFailure {
    let status = reply.status;
    let text = String::from_utf8_lossy(&reply.body);
    let mut failure = if USAGE_LIMIT_CODES.iter().any(|code| text.contains(code)) {
        RewriteFailure::new(USAGE_LIMIT, ErrorCode::RateLimited, true)
    } else {
        let (summary, code) = match status {
            401 => (
                "ChatGPT rejected the sign-in (HTTP 401). Sign in again.".to_owned(),
                ErrorCode::Authentication,
            ),
            403 if reply.refuses_token() => (
                "ChatGPT no longer accepts this sign-in (HTTP 403). Sign in again.".to_owned(),
                ErrorCode::Authentication,
            ),
            403 if scope_assumed => (PLAN_NOT_GRANTED.to_owned(), ErrorCode::Refused),
            403 => (
                "ChatGPT did not permit this request (HTTP 403).".to_owned(),
                ErrorCode::Refused,
            ),
            429 => (
                "ChatGPT is rate limiting this account (HTTP 429). Try again shortly.".to_owned(),
                ErrorCode::RateLimited,
            ),
            500..=599 => (
                format!("ChatGPT had a server problem (HTTP {status})."),
                ErrorCode::ProviderUnavailable,
            ),
            _ => (
                format!("ChatGPT rejected the request (HTTP {status})."),
                ErrorCode::ProviderUnavailable,
            ),
        };
        let message = match reply.provider_text() {
            Some(detail) => format!("{summary} ChatGPT said: {detail}"),
            None => summary,
        };
        RewriteFailure::new(message, code, true)
    };
    failure.http_status = Some(status);
    failure
}

struct CachedCatalog {
    api_base: String,
    token: [u8; 32],
    at: Instant,
    models: Vec<Model>,
}

/// The catalog fetched on key-down (or by the last rewrite), reused briefly.
#[derive(Default)]
pub(super) struct CatalogCache(Mutex<Option<CachedCatalog>>);

impl CatalogCache {
    pub(super) fn clear(&self) {
        if let Ok(mut cache) = self.0.lock() {
            *cache = None;
        }
    }
    fn get(&self, api_base: &str, token: &str) -> Option<Vec<Model>> {
        let cache = self.0.lock().ok()?;
        let cached = cache.as_ref()?;
        (cached.api_base == api_base
            && cached.token == fingerprint(token)
            && cached.at.elapsed() < CATALOG_TTL)
            .then(|| cached.models.clone())
    }
    fn put(&self, api_base: &str, token: &str, models: &[Model]) {
        if let Ok(mut cache) = self.0.lock() {
            *cache = Some(CachedCatalog {
                api_base: api_base.into(),
                token: fingerprint(token),
                at: Instant::now(),
                models: models.to_vec(),
            });
        }
    }
}

fn fingerprint(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Model {
    pub(super) slug: String,
    pub(super) display_name: String,
    /// The catalog's own `input_modalities` for this model has "image"; `None` when the
    /// catalog did not list modalities (then the model is treated as text-only).
    pub(super) image_input: Option<bool>,
}

#[derive(Deserialize)]
struct Catalog {
    models: Vec<CatalogEntry>,
}

/// Only rows the catalog marks for listing are offered; a row without a visibility or a slug
/// is skipped rather than failing the whole catalog.
#[derive(Deserialize)]
struct CatalogEntry {
    #[serde(default)]
    slug: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    visibility: Option<String>,
    #[serde(default)]
    input_modalities: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RefreshResponse {
    access_token: String,
    /// Providers may rotate the refresh token or keep it; when absent the saved one stays.
    #[serde(default)]
    refresh_token: Option<String>,
    /// RFC 6749 §6: a refresh grants the original scope unless it says otherwise, so when
    /// absent the saved scope stays.
    #[serde(default)]
    scope: Option<String>,
    token_type: String,
    expires_in: u64,
    #[serde(rename = "id_token")]
    _id_token: Option<String>,
}

fn selected_profile(state: &ChatgptState) -> Result<Profile, RewriteFailure> {
    let profile = state.read_saved()?.ok_or_else(|| {
        RewriteFailure::before(
            ErrorCode::Disconnected,
            "Connect a ChatGPT account before using its plan.",
        )
    })?;
    if !has_scope(&profile.scopes, "chatgpt.tokens.use.direct") {
        return Err(RewriteFailure::before(
            ErrorCode::Authentication,
            "ChatGPT plan usage was not granted. Sign in again and allow plan use.",
        ));
    }
    if profile.client_id.is_empty() || profile.access_token.is_empty() {
        return Err(RewriteFailure::before(
            ErrorCode::Authentication,
            "ChatGPT connection is incomplete. Sign in again.",
        ));
    }
    Ok(profile)
}

async fn current_profile(state: &ChatgptState) -> Result<Profile, RewriteFailure> {
    current_profile_within(state, 60).await
}

/// What the user is told when the provider has ended the sign-in.
const REAUTH_MESSAGE: &str = "ChatGPT access was revoked or has expired. Sign in again.";
const REFRESH_UNAVAILABLE: &str = "ChatGPT token refresh unavailable. Retry later.";

fn reauth() -> RewriteFailure {
    RewriteFailure::before(ErrorCode::Authentication, REAUTH_MESSAGE)
}

/// Why a refresh failed. Only a provider answer that ends the grant asks the user to sign
/// in again; a network error, a server error or a rate limit leaves the saved sign-in alone
/// and is simply tried again on the next use.
enum RefreshFailure {
    Revoked,
    Transient(String),
}

impl RefreshFailure {
    fn into_failure(self, state: &ChatgptState) -> RewriteFailure {
        match self {
            Self::Revoked => {
                state.needs_reauth.store(true, Ordering::Release);
                reauth()
            }
            Self::Transient(message) => {
                RewriteFailure::before(ErrorCode::ProviderUnavailable, message)
            }
        }
    }
}

/// The profile, refreshed first if its token expires within `margin` seconds.
async fn current_profile_within(
    state: &ChatgptState,
    margin: u64,
) -> Result<Profile, RewriteFailure> {
    let profile = selected_profile(state)?;
    if profile.expires_at > clock()?.saturating_add(margin) {
        return Ok(profile);
    }
    refresh(state, None, margin).await
}

/// Renews the access token under the state's refresh lock, so concurrent callers (key-down
/// prewarm, a rewrite, the model list) share a single network refresh: whoever comes second
/// finds the saved profile already renewed and returns it. Sign-in and sign-out take the
/// same lock, so a renewal never writes over a sign-in that changed meanwhile; the sign-in
/// epoch is checked again before saving all the same.
///
/// `rejected` is an access token the API just answered 401 to: it is renewed even though
/// the clock says it is valid, unless another caller has already replaced it.
async fn refresh(
    state: &ChatgptState,
    rejected: Option<&str>,
    margin: u64,
) -> Result<Profile, RewriteFailure> {
    let _guard = state.refresh_lock.lock().await;
    let epoch = state.epoch();
    let mut profile = selected_profile(state)?;
    if state.needs_reauth() && state.refused(&profile.refresh_token) {
        return Err(reauth());
    }
    match rejected {
        Some(token) if profile.access_token != token => return Ok(profile),
        Some(_) => {}
        None if profile.expires_at > clock()?.saturating_add(margin) => return Ok(profile),
        None => {}
    }
    match request_refresh(state, &profile).await {
        Ok(replacement) => {
            profile.access_token = replacement.access_token;
            if let Some(rotated) = replacement.refresh_token.filter(|token| !token.is_empty()) {
                profile.refresh_token = rotated;
            }
            if let Some(scope) = replacement.scope {
                profile.scopes = scope;
                profile.scope_assumed = false;
            }
            profile.expires_at = clock()?.saturating_add(replacement.expires_in);
            if state.epoch() != epoch {
                // Signed out or in again while the request was out: that sign-in stands.
                return Err(RewriteFailure::before(
                    ErrorCode::Disconnected,
                    "ChatGPT sign-in changed while it was being renewed.",
                ));
            }
            state.needs_reauth.store(false, Ordering::Release);
            keep_renewed_profile(state, &profile);
            Ok(profile)
        }
        Err(failure) => {
            if matches!(failure, RefreshFailure::Revoked) {
                state.remember_refused(&profile.refresh_token);
            }
            Err(failure.into_failure(state))
        }
    }
}

const SAVE_WARNING: &str = "ChatGPT sign-in was renewed but could not be saved to Keychain. Unlock Keychain so it survives a restart.";

/// Saves a renewed profile, trying twice. The renewed token is already in use by this run
/// (the Keychain store holds it in memory first), so a failed save is reported in the
/// status rather than failing the request that triggered the refresh.
fn keep_renewed_profile(state: &ChatgptState, profile: &Profile) {
    let saved = save_profile(state.store.as_ref(), profile).is_ok()
        || save_profile(state.store.as_ref(), profile).is_ok();
    if let Ok(mut error) = state.error.lock() {
        if !saved {
            *error = Some(SAVE_WARNING.into());
        } else if error.as_deref() == Some(SAVE_WARNING) {
            *error = None;
        }
    }
}

async fn request_refresh(
    state: &ChatgptState,
    profile: &Profile,
) -> Result<RefreshResponse, RefreshFailure> {
    if profile.refresh_token.is_empty() || profile.client_id == "dynamic_agent_client" {
        return Err(RefreshFailure::Revoked);
    }
    let transient = || RefreshFailure::Transient(REFRESH_UNAVAILABLE.into());
    let response = state
        .client
        .post(&state.endpoints.token)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", profile.client_id.as_str()),
            ("refresh_token", profile.refresh_token.as_str()),
            ("resource", RESOURCE),
        ])
        .send()
        .await
        .map_err(|_| transient())?;
    let status = response.status().as_u16();
    if !response.status().is_success() {
        // The grant itself was refused (invalid_grant, invalid_client, unauthorized):
        // retrying cannot help. Rate limits and server errors can.
        return Err(match status {
            400 | 401 | 403 => RefreshFailure::Revoked,
            _ => transient(),
        });
    }
    let bytes = response.bytes().await.map_err(|_| transient())?;
    if bytes.len() > MAX_BODY {
        return Err(transient());
    }
    let replacement: RefreshResponse = serde_json::from_slice(&bytes).map_err(|_| transient())?;
    if replacement.access_token.is_empty()
        || replacement.token_type != "Bearer"
        || replacement.expires_in <= 60
    {
        return Err(transient());
    }
    let granted = replacement.scope.as_deref().unwrap_or(&profile.scopes);
    if !has_scope(granted, "chatgpt.tokens.use.direct") {
        // The account still signs in but no longer grants plan use.
        return Err(RefreshFailure::Revoked);
    }
    Ok(replacement)
}

enum CatalogFailure {
    /// HTTP 401: the access token was refused; a refresh may fix it.
    Unauthorized,
    Failed(RewriteFailure),
}

async fn catalog_once(
    state: &ChatgptState,
    token: &str,
    scope_assumed: bool,
    api_base: &str,
) -> Result<Vec<Model>, CatalogFailure> {
    let failed =
        |code, message: &str| CatalogFailure::Failed(RewriteFailure::before(code, message));
    let response = state
        .client
        .get(format!("{api_base}/models"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| {
            failed(
                ErrorCode::ProviderUnavailable,
                "ChatGPT model catalog unavailable.",
            )
        })?;
    if response.status().as_u16() == 401 {
        return Err(CatalogFailure::Unauthorized);
    }
    if !response.status().is_success() {
        let reply = ErrorReply::read(response).await;
        // Same classes as a rewrite (usage limit, rate limit, refusal), but nothing was sent.
        let failure = RewriteFailure {
            sent: false,
            ..http_failure(&reply, scope_assumed)
        };
        note_refusal(state, &failure);
        return Err(CatalogFailure::Failed(failure));
    }
    let too_large = || {
        failed(
            ErrorCode::ResponseTooLarge,
            "ChatGPT model catalog is too large.",
        )
    };
    if response
        .content_length()
        .is_some_and(|length| length > MAX_CATALOG as u64)
    {
        return Err(too_large());
    }
    // Read in chunks so an oversized body is dropped at the cap, not buffered whole.
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        failed(
            ErrorCode::ProviderUnavailable,
            "ChatGPT model catalog could not be read.",
        )
    })? {
        if bytes.len() + chunk.len() > MAX_CATALOG {
            return Err(too_large());
        }
        bytes.extend_from_slice(&chunk);
    }
    let catalog: Catalog = serde_json::from_slice(&bytes).map_err(|_| {
        failed(
            ErrorCode::MalformedResponse,
            "ChatGPT model catalog is invalid.",
        )
    })?;
    let models: Vec<Model> = catalog
        .models
        .into_iter()
        .filter(|entry| entry.visibility.as_deref() == Some("list") && !entry.slug.is_empty())
        .map(|entry| Model {
            display_name: if entry.display_name.is_empty() {
                entry.slug.clone()
            } else {
                entry.display_name
            },
            image_input: entry
                .input_modalities
                .map(|modalities| modalities.iter().any(|m| m == "image")),
            slug: entry.slug,
        })
        .collect();
    state.record_image_input(&models);
    state.set_refusal(None);
    Ok(models)
}

/// The catalog with the profile's token; on a 401 the token is renewed once (shared with any
/// other caller doing the same) and the request repeated. `profile` is left holding the
/// token that worked.
async fn catalog(
    state: &ChatgptState,
    profile: &mut Profile,
    api_base: &str,
) -> Result<Vec<Model>, RewriteFailure> {
    match catalog_once(
        state,
        &profile.access_token,
        profile.scope_assumed,
        api_base,
    )
    .await
    {
        Ok(models) => Ok(models),
        Err(CatalogFailure::Failed(failure)) => Err(failure),
        Err(CatalogFailure::Unauthorized) => {
            let rejected = profile.access_token.clone();
            *profile = refresh(state, Some(&rejected), 0).await?;
            match catalog_once(
                state,
                &profile.access_token,
                profile.scope_assumed,
                api_base,
            )
            .await
            {
                Ok(models) => Ok(models),
                Err(CatalogFailure::Failed(failure)) => Err(failure),
                Err(CatalogFailure::Unauthorized) => {
                    state.needs_reauth.store(true, Ordering::Release);
                    Err(reauth())
                }
            }
        }
    }
}

/// The catalog for the model picker and for selecting a model: the one fetched on key-down,
/// at sign-in or by the last rewrite while it is fresh, else a new fetch.
pub(super) async fn models(state: &ChatgptState) -> Result<Vec<Model>, RewriteFailure> {
    models_at(state, RESOURCE).await
}

async fn models_at(state: &ChatgptState, api_base: &str) -> Result<Vec<Model>, RewriteFailure> {
    let mut profile = current_profile(state).await?;
    catalog_cached(state, &mut profile, api_base).await
}

/// The catalog from key-down if it is still fresh, else a new fetch.
async fn catalog_cached(
    state: &ChatgptState,
    profile: &mut Profile,
    api_base: &str,
) -> Result<Vec<Model>, RewriteFailure> {
    if let Some(models) = state.catalog_cache.get(api_base, &profile.access_token) {
        return Ok(models);
    }
    let models = catalog(state, profile, api_base).await?;
    state
        .catalog_cache
        .put(api_base, &profile.access_token, &models);
    Ok(models)
}

/// Runs on shortcut key-down while ChatGPT is the rewriter: refreshes a token
/// that is close to expiry, fetches the model catalog and opens the connection,
/// so none of that waits behind the speech. Best effort and bounded; a failure
/// here is not reported, because the rewrite repeats the step and reports it.
pub(super) async fn prewarm(state: &ChatgptState) {
    prewarm_at(state, RESOURCE).await;
}

async fn prewarm_at(state: &ChatgptState, api_base: &str) {
    if state.prewarming.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = tokio::time::timeout(PREWARM_BUDGET, async {
        let Ok(mut profile) = current_profile_within(state, PREWARM_MARGIN).await else {
            return;
        };
        if state
            .catalog_cache
            .get(api_base, &profile.access_token)
            .is_none()
        {
            let _ = catalog_cached(state, &mut profile, api_base).await;
            return;
        }
        // The catalog is fresh, so nothing else would touch the network before the rewrite.
        // A bodyless HEAD to the origin, without credentials or user data, opens or keeps
        // the pooled TLS connection; its answer is discarded.
        if let Ok(url) = Url::parse(api_base) {
            let _ = state
                .client
                .head(url.origin().ascii_serialization())
                .timeout(Duration::from_secs(4))
                .send()
                .await;
        }
    })
    .await;
    state.prewarming.store(false, Ordering::Release);
}

/// The Responses input for a request with a screenshot: the user turn carries the compiled
/// request and the PNG as an `input_image` data URL. The same shape as the text-only input
/// otherwise, so the developer turn and the result schema are unchanged.
pub(crate) fn image_input(policy: &str, data: &str, schema: &str, png: &[u8]) -> Value {
    use base64::Engine;
    let uri = Zeroizing::new(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    ));
    serde_json::json!([
        {"role": "developer", "content": format!("{policy}\nReturn only a JSON object conforming to this result schema: {schema}")},
        {"role": "user", "content": [
            {"type": "input_text", "text": data},
            {"type": "input_image", "image_url": uri.as_str(), "detail": "high"}
        ]}
    ])
}

fn validate_input(input: &Value) -> Result<(), RewriteFailure> {
    let invalid = |message| RewriteFailure::before(ErrorCode::Compile, message);
    let items = input
        .as_array()
        .filter(|items| !items.is_empty())
        .ok_or_else(|| invalid("ChatGPT input must be a nonempty array of messages."))?;
    if items
        .iter()
        .any(|item| !item.is_object() || item.get("role").and_then(Value::as_str) == Some("system"))
    {
        return Err(invalid("ChatGPT input contains an unsupported message."));
    }
    Ok(())
}

pub(super) async fn rewrite(
    state: &ChatgptState,
    model: &str,
    input: Value,
    before_send: impl FnOnce() -> bool,
) -> Result<String, RewriteFailure> {
    rewrite_at(state, RESOURCE, model, input, before_send).await
}

/// One rewrite inside the state's time budget. Over budget is its own failure,
/// and says whether the request had already been sent.
async fn rewrite_at(
    state: &ChatgptState,
    api_base: &str,
    model: &str,
    input: Value,
    before_send: impl FnOnce() -> bool,
) -> Result<String, RewriteFailure> {
    let budget = state.budget;
    let sent = AtomicBool::new(false);
    // Subscribed before anything is sent, so a sign-out from here on stops the request.
    let mut stop = state.abort.subscribe();
    let result = match tokio::time::timeout(
        budget.total,
        rewrite_within(state, api_base, model, input, before_send, &sent, &mut stop),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(over_budget(budget.total, sent.load(Ordering::Acquire))),
    };
    if result.is_ok() {
        state.set_refusal(None);
    }
    result
}

/// Resolves when ChatGPT is signed out (or disconnected) after `stop` was subscribed.
async fn stopped(stop: &mut tokio::sync::watch::Receiver<u64>) {
    if stop.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

fn signed_out(sent: bool) -> RewriteFailure {
    RewriteFailure::new(
        "ChatGPT was signed out, so the request was stopped.",
        ErrorCode::Cancelled,
        sent,
    )
}

async fn rewrite_within(
    state: &ChatgptState,
    api_base: &str,
    model: &str,
    input: Value,
    before_send: impl FnOnce() -> bool,
    sent: &AtomicBool,
    stop: &mut tokio::sync::watch::Receiver<u64>,
) -> Result<String, RewriteFailure> {
    let budget = state.budget;
    validate_input(&input)?;
    let mut profile = current_profile(state).await?;
    if !catalog_cached(state, &mut profile, api_base)
        .await?
        .iter()
        .any(|choice| choice.slug == model)
    {
        return Err(RewriteFailure::before(
            ErrorCode::UnavailableModel,
            "Selected model is not in the current ChatGPT catalog. Choose another model.",
        ));
    }
    let current = selected_profile(state)?;
    if current.client_id != profile.client_id
        || current.subject != profile.subject
        || current.expires_at <= clock()?.saturating_add(5)
    {
        return Err(RewriteFailure::before(
            ErrorCode::ConsentRevoked,
            "ChatGPT account changed or expired. Review the model and retry.",
        ));
    }
    // A refresh by another task (key-down prewarm) may have replaced the token meanwhile:
    // same account, newer token, so take the newer one.
    profile = current;
    if !before_send() {
        return Err(RewriteFailure::before(
            ErrorCode::ConsentRevoked,
            "ChatGPT request was cancelled before sending.",
        ));
    }
    let current = selected_profile(state)?;
    if current.client_id != profile.client_id || current.subject != profile.subject {
        return Err(RewriteFailure::before(
            ErrorCode::ConsentRevoked,
            "ChatGPT account changed before sending. Review and retry.",
        ));
    }
    profile = current;
    let payload = serde_json::to_vec(&serde_json::json!({
        "model": model,
        "input": input,
        "store": false,
        "stream": true,
    }))
    .map_err(|_| {
        RewriteFailure::before(ErrorCode::Compile, "ChatGPT request could not be encoded.")
    })?;
    sent.store(true, Ordering::Release);
    let mut renewed_after_401 = false;
    let response = loop {
        let request = state
            .client
            .post(format!("{api_base}/responses"))
            .bearer_auth(&profile.access_token)
            .timeout(Duration::from_secs(120))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(payload.clone())
            .send();
        let response = tokio::select! {
            response = tokio::time::timeout(budget.first_event, request) => response,
            _ = stopped(stop) => return Err(signed_out(true)),
        };
        let response = match response {
            Err(_) => return Err(over_budget(budget.first_event, true)),
            Ok(Err(_)) => {
                return Err(RewriteFailure::new(
                    "ChatGPT response unavailable. Check the network connection.",
                    ErrorCode::ProviderUnavailable,
                    true,
                ))
            }
            Ok(Ok(response)) => response,
        };
        if response.status().as_u16() == 401 && !renewed_after_401 {
            // The token was refused (revoked early, or the clock was off): renew it once,
            // shared with any other caller, and send the same request again.
            renewed_after_401 = true;
            let rejected = profile.access_token.clone();
            drop(response);
            profile = refresh(state, Some(&rejected), 0)
                .await
                .map_err(|failure| RewriteFailure {
                    sent: true,
                    ..failure
                })?;
            continue;
        }
        break response;
    };
    if !response.status().is_success() {
        // Any refusal here. A 401 has already been through one renewal, so a 401 now means
        // the sign-in itself is over; a 403 ends it only when it names the token.
        let reply = ErrorReply::read(response).await;
        let failure = http_failure(&reply, profile.scope_assumed);
        note_refusal(state, &failure);
        return Err(failure);
    }
    read_stream(response, stop).await
}

/// Result of "Test connection": one tiny real request, as ChatGPT answered it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectionTest {
    ok: bool,
    provider: &'static str,
    model: String,
    reported_model: Option<String>,
    latency_ms: u64,
    http_status: Option<u16>,
    message: String,
}

/// Sends a few tokens to the selected model through the same path a hotkey
/// rewrite takes (token refresh, catalog, budget), and reports the real answer
/// or the real error text. It uses a little of the user's ChatGPT plan.
pub(super) async fn test_connection(state: &ChatgptState) -> Result<ConnectionTest, String> {
    test_connection_at(state, RESOURCE).await
}

async fn test_connection_at(
    state: &ChatgptState,
    api_base: &str,
) -> Result<ConnectionTest, String> {
    let model = state.model()?;
    selected_profile(state).map_err(|failure| failure.message)?;
    let started = Instant::now();
    let outcome = rewrite_at(
        state,
        api_base,
        &model,
        serde_json::json!([{"role": "user", "content": "Reply with the single word: ok"}]),
        || true,
    )
    .await;
    let latency_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    Ok(match outcome {
        Ok(_) => ConnectionTest {
            ok: true,
            provider: "ChatGPT",
            message: format!("ChatGPT answered with {model} in {latency_ms} ms."),
            model,
            reported_model: None,
            latency_ms,
            http_status: Some(200),
        },
        Err(failure) => ConnectionTest {
            ok: false,
            provider: "ChatGPT",
            message: failure.message,
            model,
            reported_model: None,
            latency_ms,
            http_status: failure.http_status,
        },
    })
}

#[derive(Default)]
struct SseParser {
    pending: Vec<u8>,
    event: String,
    data: String,
    deltas: String,
    completed: Option<String>,
}

impl SseParser {
    fn push(&mut self, bytes: &[u8]) -> Result<(), RewriteFailure> {
        let too_large = || {
            RewriteFailure::in_stream(
                ErrorCode::ResponseTooLarge,
                "ChatGPT stream event is too large.",
            )
        };
        for &byte in bytes {
            self.pending.push(byte);
            if self.pending.len() > MAX_EVENT {
                return Err(too_large());
            }
            if byte != b'\n' {
                continue;
            }
            let mut line = std::mem::take(&mut self.pending);
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let line = std::str::from_utf8(&line).map_err(|_| {
                RewriteFailure::in_stream(
                    ErrorCode::MalformedResponse,
                    "ChatGPT stream contains invalid text.",
                )
            })?;
            if line.is_empty() {
                self.dispatch()?;
            } else if let Some(name) = line.strip_prefix("event:") {
                self.event = name.trim_start().to_owned();
            } else if let Some(data) = line.strip_prefix("data:") {
                if !self.data.is_empty() {
                    self.data.push('\n');
                }
                self.data.push_str(data.trim_start());
                if self.data.len() > MAX_EVENT {
                    return Err(too_large());
                }
            }
        }
        Ok(())
    }

    fn dispatch(&mut self) -> Result<(), RewriteFailure> {
        let invalid =
            |message: &str| RewriteFailure::in_stream(ErrorCode::MalformedResponse, message);
        if self.data.is_empty() {
            self.event.clear();
            return Ok(());
        }
        if self.completed.is_some() {
            return Err(invalid("ChatGPT stream continued after completion."));
        }
        if self.data == "[DONE]" {
            return Err(invalid("ChatGPT stream ended without response.completed."));
        }
        let event: Value = serde_json::from_str(&self.data)
            .map_err(|_| invalid("ChatGPT stream event is invalid."))?;
        let kind = event["type"]
            .as_str()
            .ok_or_else(|| invalid("ChatGPT stream event has no type."))?;
        if !self.event.is_empty() && self.event != kind {
            return Err(invalid("ChatGPT stream event type mismatch."));
        }
        let too_long = || {
            RewriteFailure::in_stream(
                ErrorCode::ResponseTooLarge,
                "ChatGPT response text is too large.",
            )
        };
        match kind {
            "response.output_text.delta" => {
                let delta = event["delta"]
                    .as_str()
                    .ok_or_else(|| invalid("ChatGPT text delta is invalid."))?;
                if self.deltas.len().saturating_add(delta.len()) > MAX_TEXT {
                    return Err(too_long());
                }
                self.deltas.push_str(delta);
            }
            "response.completed" => {
                let response = &event["response"];
                if response["status"] != "completed" {
                    return Err(invalid("ChatGPT response was not completed."));
                }
                let mut text = String::new();
                let mut refusal = None;
                for item in response["output"].as_array().into_iter().flatten() {
                    if item["type"] != "message" || item["role"] != "assistant" {
                        continue;
                    }
                    let content = item["content"]
                        .as_array()
                        .ok_or_else(|| invalid("ChatGPT completed message is invalid."))?;
                    for part in content {
                        if part["type"] == "output_text" {
                            let part = part["text"]
                                .as_str()
                                .ok_or_else(|| invalid("ChatGPT completed text is invalid."))?;
                            if text.len().saturating_add(part.len()) > MAX_TEXT {
                                return Err(too_long());
                            }
                            text.push_str(part);
                        } else if part["type"] == "refusal" {
                            refusal = Some(
                                part["refusal"]
                                    .as_str()
                                    .unwrap_or("")
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .take(240)
                                    .collect::<String>(),
                            );
                        }
                    }
                }
                // A refusal is the model's answer: whatever streamed before it is never
                // taken as the text.
                if text.is_empty() {
                    if let Some(reason) = refusal {
                        return Err(RewriteFailure::in_stream(
                            ErrorCode::Refused,
                            if reason.trim().is_empty() {
                                "ChatGPT declined this request.".to_owned()
                            } else {
                                format!("ChatGPT declined this request. ChatGPT said: {reason}")
                            },
                        ));
                    }
                    // The final event may omit the text it already streamed (no `output`, or
                    // one with no assistant text); the deltas then hold the whole answer.
                    text = std::mem::take(&mut self.deltas);
                }
                if text.is_empty() {
                    return Err(invalid("ChatGPT completed without final text."));
                }
                self.completed = Some(text);
            }
            "response.failed" | "response.incomplete" | "error" => {
                if USAGE_LIMIT_CODES
                    .iter()
                    .any(|code| self.data.contains(code))
                {
                    return Err(RewriteFailure::in_stream(
                        ErrorCode::RateLimited,
                        USAGE_LIMIT,
                    ));
                }
                let detail = event["response"]["error"]["message"]
                    .as_str()
                    .or_else(|| event["error"]["message"].as_str())
                    .map(|m| {
                        m.chars()
                            .filter(|c| !c.is_control())
                            .take(240)
                            .collect::<String>()
                    })
                    .filter(|m| !m.trim().is_empty());
                return Err(RewriteFailure::in_stream(
                    ErrorCode::ProviderUnavailable,
                    match detail {
                        Some(detail) => {
                            format!("ChatGPT response did not complete. ChatGPT said: {detail}")
                        }
                        None => "ChatGPT response did not complete successfully.".into(),
                    },
                ));
            }
            _ => {}
        }
        self.event.clear();
        self.data.clear();
        Ok(())
    }
}

async fn read_stream(
    mut response: reqwest::Response,
    stop: &mut tokio::sync::watch::Receiver<u64>,
) -> Result<String, RewriteFailure> {
    let mut parser = SseParser::default();
    loop {
        let chunk = tokio::select! {
            chunk = response.chunk() => chunk,
            // Dropping the response closes the connection, so the provider stops too.
            _ = stopped(stop) => return Err(signed_out(true)),
        };
        let Some(chunk) = chunk.map_err(|_| {
            RewriteFailure::in_stream(
                ErrorCode::ProviderUnavailable,
                "ChatGPT response stream was interrupted.",
            )
        })?
        else {
            break;
        };
        parser.push(&chunk)?;
        if let Some(text) = parser.completed.take() {
            return Ok(text);
        }
    }
    Err(RewriteFailure::in_stream(
        ErrorCode::ProviderUnavailable,
        "ChatGPT stream ended without response.completed.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    fn state(store: Arc<Memory>, token: String) -> ChatgptState {
        ChatgptState {
            store,
            endpoints: Endpoints {
                token,
                ..Endpoints::default()
            },
            ..ChatgptState::default()
        }
    }

    fn profile(store: &Memory, expired: bool) {
        save_profile(
            store,
            &Profile {
                host_id: "urn:uuid:test".into(),
                client_id: "oaiapp_test".into(),
                subject: "subject".into(),
                email: None,
                access_token: "old".into(),
                refresh_token: "refresh".into(),
                id_token: "id".into(),
                scopes: "chatgpt.tokens.use.direct".into(),
                expires_at: now().unwrap() + if expired { 0 } else { 3600 },
                scope_assumed: false,
            },
        )
        .unwrap();
    }

    async fn serve(replies: Vec<String>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        tokio::spawn(async move {
            for reply in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut chunk = [0; 4096];
                    let count = stream.read(&mut chunk).await.unwrap();
                    if count == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(start) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&bytes[..start]);
                        let length = head
                            .lines()
                            .find_map(|line| {
                                let lower = line.to_ascii_lowercase();
                                lower
                                    .strip_prefix("content-length:")
                                    .and_then(|value| value.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= start + 4 + length {
                            break;
                        }
                    }
                }
                recorded
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&bytes).into_owned());
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        (address, requests)
    }

    fn reply(body: &str, content_type: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    fn catalog_reply() -> String {
        reply(
            r#"{"models":[{"slug":"good","display_name":"Good","visibility":"list"},{"slug":"hidden","display_name":"Hidden","visibility":"hidden"}]}"#,
            "application/json",
        )
    }

    #[tokio::test]
    async fn a_catalog_with_long_model_instructions_is_accepted() {
        let instructions = "x".repeat(1024 * 1024);
        let body = format!(
            r#"{{"models":[{{"slug":"good","display_name":"Good","visibility":"list","base_instructions":"{instructions}"}}]}}"#
        );
        let (base, _) = serve(vec![reply(&body, "application/json")]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store.clone(), format!("{base}/token"));
        let mut current = current_profile(&state).await.unwrap();
        assert_eq!(
            catalog(&state, &mut current, &base).await.unwrap(),
            vec![Model {
                slug: "good".into(),
                display_name: "Good".into(),
                image_input: None,
            }]
        );
    }

    #[tokio::test]
    async fn a_catalog_past_the_cap_is_refused() {
        let instructions = "x".repeat(MAX_CATALOG);
        let body = format!(
            r#"{{"models":[{{"slug":"good","visibility":"list","base_instructions":"{instructions}"}}]}}"#
        );
        let (base, _) = serve(vec![reply(&body, "application/json")]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store.clone(), format!("{base}/token"));
        let mut current = current_profile(&state).await.unwrap();
        assert_eq!(
            catalog(&state, &mut current, &base)
                .await
                .unwrap_err()
                .message,
            "ChatGPT model catalog is too large."
        );
    }

    #[tokio::test]
    async fn refresh_and_catalog_keep_only_listed_models() {
        let refresh = reply(
            r#"{"access_token":"new","refresh_token":"rotated","scope":"chatgpt.tokens.use.direct","token_type":"Bearer","expires_in":3600}"#,
            "application/json",
        );
        let (base, requests) = serve(vec![refresh, catalog_reply()]).await;
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = state(store.clone(), format!("{base}/token"));
        let mut current = current_profile(&state).await.unwrap();
        assert_eq!(
            catalog(&state, &mut current, &base).await.unwrap(),
            vec![Model {
                slug: "good".into(),
                display_name: "Good".into(),
                image_input: None,
            }]
        );
        assert_eq!(
            read_profile(store.as_ref()).unwrap().unwrap().refresh_token,
            "rotated"
        );
        let requests = requests.lock().unwrap();
        assert!(requests[0].starts_with("POST /token"));
        assert!(requests[0].contains("grant_type=refresh_token"));
        assert!(requests[1].starts_with("GET /models"));
        assert!(requests[1]
            .to_ascii_lowercase()
            .contains("authorization: bearer new"));
    }

    /// The catalog's own modalities decide image input (nothing is guessed from a model name), and
    /// a screenshot request really carries the image on the wire.
    #[tokio::test]
    async fn catalog_modalities_decide_image_input_and_the_screenshot_is_in_the_responses_body() {
        let catalog = reply(
            r#"{"models":[
                {"slug":"vision","display_name":"Vision","visibility":"list","input_modalities":["text","image"]},
                {"slug":"texty","display_name":"Texty","visibility":"list","input_modalities":["text"]},
                {"slug":"silent","display_name":"Silent","visibility":"list"}]}"#,
            "application/json",
        );
        let (base, requests) = serve(vec![catalog, reply(OK_SSE, "text/event-stream")]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let mut current = current_profile(&state).await.unwrap();
        let models = catalog_for_test(&state, &mut current, &base).await;
        assert_eq!(
            models.iter().map(|m| m.image_input).collect::<Vec<_>>(),
            vec![Some(true), Some(false), None]
        );
        for (slug, expected) in [
            ("vision", Some(true)),
            ("texty", Some(false)),
            ("silent", None),
            ("unlisted", None),
        ] {
            *state.selected_model.lock().unwrap() = Some(slug.into());
            assert_eq!(state.selected_image_input(), expected, "{slug}");
        }
        // The same png bytes arrive as a base64 data URL in the user turn.
        let png = b"\x89PNG\r\n\x1a\nnot-really-pixels".to_vec();
        let input = image_input("policy", "{\"user_request\":\"hi\"}", "{}", &png);
        assert_eq!(
            rewrite_at(&state, &base, "vision", input, || true)
                .await
                .unwrap(),
            "ok"
        );
        let requests = requests.lock().unwrap();
        let body = requests[1].split("\r\n\r\n").nth(1).unwrap();
        let wire: Value = serde_json::from_str(body).unwrap();
        let parts = &wire["input"][1]["content"];
        assert_eq!(parts[0]["type"], "input_text");
        assert_eq!(parts[1]["type"], "input_image");
        use base64::Engine;
        assert_eq!(
            parts[1]["image_url"],
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&png)
            )
        );
    }
    async fn catalog_for_test(
        state: &ChatgptState,
        profile: &mut Profile,
        base: &str,
    ) -> Vec<Model> {
        catalog_cached(state, profile, base).await.unwrap()
    }

    #[tokio::test]
    async fn rewrite_requires_fresh_slug_and_consent_before_post() {
        let (base, requests) = serve(vec![catalog_reply(), catalog_reply()]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let input = serde_json::json!([{"role":"user","content":"hello"}]);
        let unlisted = rewrite_at(&state, &base, "hidden", input, || true)
            .await
            .unwrap_err();
        assert_eq!(unlisted.code, ErrorCode::UnavailableModel);
        assert!(!unlisted.sent);
        assert_eq!(requests.lock().unwrap().len(), 1);
        // The catalog just fetched is still fresh, so the next check reuses it
        // and still refuses to send when consent says no.
        let input = serde_json::json!([{"role":"user","content":"hello"}]);
        let refused = rewrite_at(&state, &base, "good", input, || false)
            .await
            .unwrap_err();
        assert!(!refused.sent);
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    fn http_reply(status: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    const OK_SSE: &str = "event: response.completed\r\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"ok\"}]}]}}\r\n\r\n";

    /// Answers the first `before` connections from `replies`, then reads the next
    /// request and goes quiet (after writing `partial`, if any) for `stall`.
    async fn serve_then_stall(
        replies: Vec<String>,
        partial: Option<String>,
        stall: Duration,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        tokio::spawn(async move {
            for reply in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut chunk = [0; 8192];
                let count = stream.read(&mut chunk).await.unwrap();
                recorded
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&chunk[..count]).into_owned());
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut chunk = [0; 8192];
            let count = stream.read(&mut chunk).await.unwrap();
            recorded
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&chunk[..count]).into_owned());
            if let Some(partial) = partial {
                stream.write_all(partial.as_bytes()).await.unwrap();
            }
            tokio::time::sleep(stall).await;
        });
        (address, requests)
    }

    fn budgeted(store: Arc<Memory>, total_ms: u64, first_event_ms: u64) -> ChatgptState {
        ChatgptState {
            budget: Budget {
                total: Duration::from_millis(total_ms),
                first_event: Duration::from_millis(first_event_ms),
            },
            ..state(store, String::new())
        }
    }

    fn hello() -> Value {
        serde_json::json!([{"role":"user","content":"hello"}])
    }

    #[tokio::test]
    async fn no_first_response_within_the_budget_is_over_budget_and_was_sent() {
        let (base, _) = serve_then_stall(vec![catalog_reply()], None, Duration::from_secs(5)).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = budgeted(store, 3000, 300);
        let started = Instant::now();
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(failure.code, ErrorCode::Timeout);
        assert!(failure.sent, "the request had left this Mac");
        assert!(failure.message.starts_with("ChatGPT did not answer within"));
    }

    #[tokio::test]
    async fn a_stream_that_stalls_after_starting_hits_the_total_budget() {
        let partial = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
        let (base, _) = serve_then_stall(
            vec![catalog_reply()],
            Some(partial.into()),
            Duration::from_secs(5),
        )
        .await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = budgeted(store, 600, 5000);
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Timeout);
        assert!(failure.sent);
    }

    #[tokio::test]
    async fn a_stall_before_anything_is_sent_is_over_budget_and_not_sent() {
        let (base, _) = serve_then_stall(vec![], None, Duration::from_secs(5)).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = budgeted(store, 400, 5000);
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Timeout);
        assert!(!failure.sent, "nothing had been sent yet");
    }

    fn error_reply(status: u16, header: Option<&str>, body: &[u8]) -> ErrorReply {
        ErrorReply {
            status,
            www_authenticate: header.map(str::to_owned),
            body: body.to_vec(),
        }
    }

    fn failure_for(status: u16, body: &[u8]) -> RewriteFailure {
        http_failure(&error_reply(status, None, body), false)
    }

    #[test]
    fn http_failures_keep_the_status_and_the_providers_own_words() {
        let limit = failure_for(
            429,
            br#"{"error":{"code":"subscription_sharing_usage_limit_exceeded","message":"Plan limit"}}"#,
        );
        assert_eq!(limit.code, ErrorCode::RateLimited);
        assert_eq!(limit.message, USAGE_LIMIT);
        assert_eq!(limit.http_status, Some(429));
        let plain_429 = failure_for(429, b"{}");
        assert_eq!(plain_429.code, ErrorCode::RateLimited);
        assert_ne!(
            plain_429.message, USAGE_LIMIT,
            "not claimed as the plan limit"
        );
        let denied = failure_for(401, br#"{"error":{"message":"Token expired"}}"#);
        assert_eq!(denied.code, ErrorCode::Authentication);
        assert!(denied.message.ends_with("Token expired"));
        assert_eq!(
            failure_for(503, b"upstream").code,
            ErrorCode::ProviderUnavailable
        );
        assert_eq!(failure_for(400, b"").code, ErrorCode::ProviderUnavailable);
        assert!(failure_for(400, b"").sent);
    }

    /// Only a 403 that names the token ends the sign-in; any other 403 is a refusal of its own.
    #[test]
    fn a_403_ends_the_sign_in_only_when_it_names_the_token() {
        for (header, body) in [
            (Some(r#"Bearer error="invalid_token""#), &b"{}"[..]),
            (
                Some(r#"Bearer realm="api", error="insufficient_scope""#),
                b"",
            ),
            (None, br#"{"error":{"code":"token_revoked","message":"x"}}"#),
            (None, br#"{"error":"invalid_token"}"#),
        ] {
            let failure = http_failure(&error_reply(403, header, body), false);
            assert_eq!(failure.code, ErrorCode::Authentication, "{header:?}");
        }
        for (header, body) in [
            (
                None,
                &br#"{"error":{"code":"unsupported_country_region_territory"}}"#[..],
            ),
            (Some(r#"Bearer realm="api""#), b"<html>Access denied</html>"),
            (
                None,
                br#"{"error":{"message":"invalid_token appears only in text"}}"#,
            ),
        ] {
            let failure = http_failure(&error_reply(403, header, body), false);
            assert_eq!(failure.code, ErrorCode::Refused, "{body:?}");
        }
        // The provider's own words reach the status.
        let failure = failure_for(403, br#"{"error":{"message":"Not in your region"}}"#);
        assert!(failure.message.ends_with("Not in your region"));
        // A sign-in whose scope was assumed reads as plan use not granted.
        assert_eq!(
            http_failure(&error_reply(403, None, b"{}"), true).message,
            PLAN_NOT_GRANTED
        );
        assert_ne!(failure_for(403, b"{}").message, PLAN_NOT_GRANTED);
    }

    fn refresh_reply(access: &str, refresh: Option<&str>) -> String {
        let rotated = refresh
            .map(|token| format!(r#""refresh_token":"{token}","#))
            .unwrap_or_default();
        reply(
            &format!(
                r#"{{"access_token":"{access}",{rotated}"scope":"chatgpt.tokens.use.direct","token_type":"Bearer","expires_in":3600}}"#
            ),
            "application/json",
        )
    }

    fn body_of(request: &str) -> &str {
        request.split("\r\n\r\n").nth(1).unwrap_or("")
    }

    fn stored(store: &Memory) -> Profile {
        read_profile(store).unwrap().unwrap()
    }

    /// A 401 from the API is not the end: the token is renewed once and the very same request
    /// is sent again, with the new token, and the rotated refresh token is saved.
    #[tokio::test]
    async fn a_401_refreshes_the_token_and_retries_the_request_once() {
        let denied = http_reply(
            "401 Unauthorized",
            r#"{"error":{"message":"Token expired"}}"#,
        );
        let (base, requests) = serve(vec![
            catalog_reply(),
            denied,
            refresh_reply("fresh", Some("rotated")),
            reply(OK_SSE, "text/event-stream"),
        ])
        .await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store.clone(), format!("{base}/token"));
        let text = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap();
        assert_eq!(text, "ok");
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 4, "{requests:?}");
        assert!(requests[1].starts_with("POST /responses"));
        assert!(requests[1]
            .to_ascii_lowercase()
            .contains("authorization: bearer old"));
        assert!(requests[2].starts_with("POST /token"));
        assert!(requests[2].contains("grant_type=refresh_token"));
        assert!(requests[2].contains("refresh_token=refresh"));
        assert!(requests[3].starts_with("POST /responses"));
        assert!(requests[3]
            .to_ascii_lowercase()
            .contains("authorization: bearer fresh"));
        assert_eq!(body_of(&requests[1]), body_of(&requests[3]), "same request");
        let saved = stored(&store);
        assert_eq!(saved.access_token, "fresh");
        assert_eq!(saved.refresh_token, "rotated");
        assert!(!state.needs_reauth());
    }

    /// A second 401, with a token just renewed, is the end of the sign-in: one retry only,
    /// then the one "Sign in again" outcome.
    #[tokio::test]
    async fn a_401_after_the_retry_asks_to_sign_in_again_without_a_third_try() {
        let denied = || http_reply("401 Unauthorized", r#"{"error":{"message":"Revoked"}}"#);
        let (base, requests) = serve(vec![
            catalog_reply(),
            denied(),
            refresh_reply("fresh", None),
            denied(),
        ])
        .await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store.clone(), format!("{base}/token"));
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Authentication);
        assert_eq!(requests.lock().unwrap().len(), 4, "no third attempt");
        assert!(state.needs_reauth());
        assert_eq!(
            stored(&store).refresh_token,
            "refresh",
            "a response with no new refresh token keeps the saved one"
        );
    }

    /// The provider ending the grant: one "Sign in again" outcome, the saved sign-in is left
    /// as is, and the refused token is not sent to the provider again.
    #[tokio::test]
    async fn a_refused_refresh_token_asks_once_to_sign_in_again() {
        let revoked = http_reply("400 Bad Request", r#"{"error":"invalid_grant"}"#);
        let (base, requests) = serve(vec![revoked]).await;
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = state(store.clone(), format!("{base}/token"));
        let first = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(first.code, ErrorCode::Authentication);
        assert!(!first.sent, "nothing left this Mac");
        assert!(state.needs_reauth());
        assert!(state.status().unwrap().needs_reauth);
        // Dictating again does not hit the provider again, and says the same one thing.
        let second = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(second.code, ErrorCode::Authentication);
        assert_eq!(
            requests.lock().unwrap().len(),
            1,
            "one refresh attempt only"
        );
        // A new sign-in brings a different refresh token, which is tried again.
        let mut signed_in_again = stored(&store);
        signed_in_again.refresh_token = "new-grant".into();
        save_profile(store.as_ref(), &signed_in_again).unwrap();
        assert!(!state.refused("new-grant"));
    }

    /// A passing problem (server error, rate limit, no network) must not ask the user to sign
    /// in again and must not mark the sign-in as ended.
    #[tokio::test]
    async fn a_passing_refresh_problem_never_asks_to_sign_in_again() {
        for status in ["503 Service Unavailable", "429 Too Many Requests"] {
            let (base, _) = serve(vec![http_reply(status, "{}")]).await;
            let store = Arc::new(Memory::default());
            profile(&store, true);
            let state = state(store.clone(), format!("{base}/token"));
            let failure = rewrite_at(&state, &base, "good", hello(), || true)
                .await
                .unwrap_err();
            assert_eq!(failure.code, ErrorCode::ProviderUnavailable, "{status}");
            assert!(!state.needs_reauth(), "{status}");
            assert_eq!(
                stored(&store).refresh_token,
                "refresh",
                "kept for next time"
            );
        }
        // No network at all.
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = state(store, "http://127.0.0.1:9/token".into());
        let failure = current_profile(&state).await.err().unwrap();
        assert_eq!(failure.code, ErrorCode::ProviderUnavailable);
        assert!(!state.needs_reauth());
    }

    /// Several tasks needing a token at once (key-down prewarm, a rewrite, the model list)
    /// cause one refresh; every one of them ends up with the same new token.
    #[tokio::test]
    async fn concurrent_refreshes_share_one_network_refresh() {
        let (base, requests) = serve(vec![refresh_reply("shared", Some("rotated"))]).await;
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = Arc::new(state(store.clone(), format!("{base}/token")));
        let mut tasks = Vec::new();
        for _ in 0..6 {
            let state = state.clone();
            tasks.push(tokio::spawn(async move {
                current_profile(&state).await.unwrap().access_token.clone()
            }));
        }
        for task in tasks {
            assert_eq!(task.await.unwrap(), "shared");
        }
        assert_eq!(requests.lock().unwrap().len(), 1);
        assert_eq!(stored(&store).refresh_token, "rotated");
    }

    /// A token with time left is used as is; one inside the margin is renewed before use.
    #[tokio::test]
    async fn a_token_is_renewed_before_it_expires_and_not_earlier() {
        let (base, requests) = serve(vec![refresh_reply("fresh", Some("rotated"))]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store.clone(), format!("{base}/token"));
        assert_eq!(current_profile(&state).await.unwrap().access_token, "old");
        assert!(
            requests.lock().unwrap().is_empty(),
            "an hour left: no refresh"
        );
        // 30 seconds left is inside the 60 second margin.
        let mut nearly = stored(&store);
        nearly.expires_at = now().unwrap() + 30;
        save_profile(store.as_ref(), &nearly).unwrap();
        assert_eq!(current_profile(&state).await.unwrap().access_token, "fresh");
        assert_eq!(requests.lock().unwrap().len(), 1);
        let saved = stored(&store);
        assert_eq!(saved.refresh_token, "rotated");
        assert!(saved.expires_at > now().unwrap() + 3000);
    }

    /// Relaunch: a new process (a new state over the same Keychain) finds the saved sign-in,
    /// uses a still-valid token without any network call, and after the token expires renews
    /// it with the refresh token the previous run saved.
    #[tokio::test]
    async fn a_relaunch_reloads_the_saved_sign_in_and_keeps_renewing_it() {
        let (base, requests) = serve(vec![
            refresh_reply("run-one", Some("rotated-one")),
            refresh_reply("run-two", Some("rotated-two")),
        ])
        .await;
        let keychain = Arc::new(Memory::default());
        profile(&keychain, true);
        {
            let first_run = state(keychain.clone(), format!("{base}/token"));
            assert_eq!(
                current_profile(&first_run).await.unwrap().access_token,
                "run-one"
            );
        }
        // The app quits and starts again: nothing carried over but the Keychain.
        let second_run = state(keychain.clone(), format!("{base}/token"));
        assert!(second_run.sign_in_saved());
        assert_eq!(second_run.status().unwrap().phase, "connected");
        assert_eq!(
            current_profile(&second_run).await.unwrap().access_token,
            "run-one"
        );
        assert_eq!(requests.lock().unwrap().len(), 1, "valid token: no network");
        // Days later the token has expired; the saved refresh token renews it.
        let mut expired = stored(&keychain);
        expired.expires_at = now().unwrap();
        save_profile(keychain.as_ref(), &expired).unwrap();
        assert_eq!(second_run.status().unwrap().phase, "connected");
        assert_eq!(
            current_profile(&second_run).await.unwrap().access_token,
            "run-two"
        );
        let requests = requests.lock().unwrap();
        assert!(requests[0].contains("refresh_token=refresh"));
        assert!(
            requests[1].contains("refresh_token=rotated-one"),
            "the second run renews with the token the first run saved"
        );
        assert_eq!(stored(&keychain).refresh_token, "rotated-two");
    }

    /// The model list gets the same treatment as a rewrite: a 401 renews the token and retries.
    #[tokio::test]
    async fn a_401_on_the_model_list_renews_and_retries() {
        let denied = http_reply("401 Unauthorized", "{}");
        let (base, requests) = serve(vec![
            denied,
            refresh_reply("fresh", Some("rotated")),
            catalog_reply(),
        ])
        .await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, format!("{base}/token"));
        let mut current = current_profile(&state).await.unwrap();
        let models = catalog(&state, &mut current, &base).await.unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(current.access_token, "fresh");
        assert!(requests.lock().unwrap()[2]
            .to_ascii_lowercase()
            .contains("authorization: bearer fresh"));
    }

    #[tokio::test]
    async fn a_usage_limit_in_the_stream_is_reported_as_the_usage_limit() {
        let sse = "data: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\"}}}\n\n";
        let (base, _) = serve(vec![catalog_reply(), reply(sse, "text/event-stream")]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::RateLimited);
        assert_eq!(failure.message, USAGE_LIMIT);
        assert!(failure.sent);
    }

    #[tokio::test]
    async fn a_failed_response_carries_the_providers_message() {
        let sse = "data: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"code\":\"server_error\",\"message\":\"The model is overloaded\"}}}\n\n";
        let mut parser = SseParser::default();
        let error = parser.push(sse.as_bytes()).unwrap_err();
        assert!(
            error.message.contains("The model is overloaded"),
            "{error:?}"
        );
        assert_eq!(error.code, ErrorCode::ProviderUnavailable);
        assert!(error.sent);
    }

    #[tokio::test]
    async fn key_down_prewarm_refreshes_a_near_expiry_token_and_fetches_the_catalog_once() {
        let refresh = reply(
            r#"{"access_token":"new","refresh_token":"rotated","scope":"chatgpt.tokens.use.direct","token_type":"Bearer","expires_in":3600}"#,
            "application/json",
        );
        let (base, requests) = serve(vec![
            refresh,
            catalog_reply(),
            reply(OK_SSE, "text/event-stream"),
        ])
        .await;
        let store = Arc::new(Memory::default());
        // Valid for 5 more minutes: fine for a rewrite now, too close for one after speech.
        save_profile(
            store.as_ref(),
            &Profile {
                host_id: "urn:uuid:test".into(),
                client_id: "oaiapp_test".into(),
                subject: "subject".into(),
                email: None,
                access_token: "old".into(),
                refresh_token: "refresh".into(),
                id_token: "id".into(),
                scopes: "chatgpt.tokens.use.direct".into(),
                expires_at: now().unwrap() + 300,
                scope_assumed: false,
            },
        )
        .unwrap();
        let state = state(store, format!("{base}/token"));
        prewarm_at(&state, &base).await;
        assert_eq!(requests.lock().unwrap().len(), 2, "refresh and catalog");
        let text = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap();
        assert_eq!(text, "ok");
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3, "the rewrite fetched nothing else first");
        assert!(requests[2].starts_with("POST /responses"));
        assert!(requests[2]
            .to_ascii_lowercase()
            .contains("authorization: bearer new"));
    }

    /// RFC 6749 lets a refresh reply leave `scope` out; the scope granted at sign-in stays,
    /// and plan use keeps working.
    #[tokio::test]
    async fn a_refresh_reply_without_scope_keeps_the_granted_scope() {
        let refresh = reply(
            r#"{"access_token":"new","token_type":"Bearer","expires_in":3600}"#,
            "application/json",
        );
        let (base, _) = serve(vec![refresh]).await;
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = state(store.clone(), format!("{base}/token"));
        assert_eq!(current_profile(&state).await.unwrap().access_token, "new");
        assert_eq!(stored(&store).scopes, "chatgpt.tokens.use.direct");
        assert!(!state.needs_reauth());
    }

    /// One catalog row without a visibility (or a slug) is skipped, not fatal to the list.
    #[tokio::test]
    async fn a_catalog_row_without_visibility_is_skipped() {
        let body = reply(
            r#"{"models":[{"slug":"bare"},{"display_name":"No slug","visibility":"list"},{"slug":"good","display_name":"Good","visibility":"list"}]}"#,
            "application/json",
        );
        let (base, _) = serve(vec![body]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let mut current = current_profile(&state).await.unwrap();
        let models = catalog(&state, &mut current, &base).await.unwrap();
        assert_eq!(
            models.iter().map(|m| m.slug.as_str()).collect::<Vec<_>>(),
            ["good"]
        );
    }

    /// The model picker, selecting a model and the rewrite share one catalog download.
    #[tokio::test]
    async fn the_model_list_and_selection_reuse_a_fresh_catalog() {
        let (base, requests) = serve(vec![catalog_reply()]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        for _ in 0..3 {
            assert_eq!(models_at(&state, &base).await.unwrap().len(), 1);
        }
        assert_eq!(requests.lock().unwrap().len(), 1);
    }

    /// Each way a rewrite can fail before or after sending carries its own kind; nothing is
    /// inferred from the wording.
    #[tokio::test]
    async fn failures_carry_their_kind() {
        // No sign-in saved.
        let state_without = state(Arc::new(Memory::default()), String::new());
        let failure = rewrite_at(
            &state_without,
            "http://127.0.0.1:9",
            "good",
            hello(),
            || true,
        )
        .await
        .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Disconnected);

        // Keychain locked or access denied.
        let store = Arc::new(Memory::default());
        profile(&store, false);
        store.locked.store(true, Ordering::Release);
        let locked = state(store, String::new());
        let failure = rewrite_at(&locked, "http://127.0.0.1:9", "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::KeychainLockedOrDenied);
        assert!(!failure.sent);

        // A sign-in without plan use.
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let mut no_plan = stored(&store);
        no_plan.scopes = "openid".into();
        save_profile(store.as_ref(), &no_plan).unwrap();
        let failure = rewrite_at(
            &state(store, String::new()),
            "http://127.0.0.1:9",
            "good",
            hello(),
            || true,
        )
        .await
        .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Authentication);
    }

    /// A 403 that does not name the token (an account not entitled, a region, a firewall
    /// page) leaves the sign-in alone and explains itself once in the status.
    #[tokio::test]
    async fn a_403_without_a_token_signal_keeps_the_sign_in() {
        let denied = http_reply("403 Forbidden", r#"{"error":{"message":"No plan access"}}"#);
        let (base, _) = serve(vec![catalog_reply(), denied]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Refused);
        assert_eq!(failure.http_status, Some(403));
        assert!(failure.sent);
        assert!(!state.needs_reauth());
        let status = state.status().unwrap();
        assert!(!status.needs_reauth);
        assert_eq!(status.phase, "connected");
        assert_eq!(status.error, Some(failure.message));
        // The next success clears the explanation.
        let (base, _) = serve(vec![catalog_reply(), reply(OK_SSE, "text/event-stream")]).await;
        rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap();
        assert_eq!(state.status().unwrap().error, None);
    }

    /// A 403 naming the token asks the user to sign in again.
    #[tokio::test]
    async fn a_403_naming_the_token_asks_to_sign_in_again() {
        let denied = String::from(
            "HTTP/1.1 403 Forbidden\r\nWWW-Authenticate: Bearer error=\"invalid_token\"\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
        );
        let (base, _) = serve(vec![catalog_reply(), denied]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let failure = rewrite_at(&state, &base, "good", hello(), || true)
            .await
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Authentication);
        assert!(state.needs_reauth());
        assert!(state.status().unwrap().needs_reauth);
    }

    /// The catalog is classified like a rewrite reply, but nothing was sent for a rewrite.
    #[tokio::test]
    async fn catalog_refusals_carry_their_kind_and_were_not_sent() {
        for (status, body, code, reauth) in [
            ("429 Too Many Requests", "{}", ErrorCode::RateLimited, false),
            (
                "429 Too Many Requests",
                r#"{"error":{"code":"subscription_sharing_usage_limit_exceeded"}}"#,
                ErrorCode::RateLimited,
                false,
            ),
            ("403 Forbidden", "{}", ErrorCode::Refused, false),
            (
                "403 Forbidden",
                r#"{"error":{"code":"invalid_token"}}"#,
                ErrorCode::Authentication,
                true,
            ),
            (
                "503 Service Unavailable",
                "{}",
                ErrorCode::ProviderUnavailable,
                false,
            ),
        ] {
            let (base, _) = serve(vec![http_reply(status, body)]).await;
            let store = Arc::new(Memory::default());
            profile(&store, false);
            let state = state(store, String::new());
            let failure = models_at(&state, &base).await.unwrap_err();
            assert_eq!(failure.code, code, "{status} {body}");
            assert!(!failure.sent, "{status}");
            assert_eq!(state.needs_reauth(), reauth, "{status}");
        }
    }

    /// Reads one whole HTTP request from `stream`.
    async fn read_request(stream: &mut tokio::net::TcpStream) -> String {
        let mut bytes = Vec::new();
        loop {
            let mut chunk = [0; 4096];
            let count = stream.read(&mut chunk).await.unwrap();
            if count == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..count]);
            if let Some(start) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&bytes[..start]).to_ascii_lowercase();
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if bytes.len() >= start + 4 + length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// A local issuer whose token endpoint holds the first request until `release` fires.
    /// It says on `arrived` when that request is in, then answers discovery and revocation.
    struct HeldIssuer {
        base: String,
        arrived: tokio::sync::oneshot::Receiver<()>,
        release: tokio::sync::oneshot::Sender<()>,
        requests: tokio::task::JoinHandle<Vec<String>>,
    }

    async fn held_issuer(renewal: String, later: usize) -> HeldIssuer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (arrived_tx, arrived) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let discovery = format!(r#"{{"issuer":"{base}","revocation_endpoint":"{base}/revoke"}}"#);
        let requests = tokio::spawn(async move {
            let mut requests = Vec::new();
            let (mut stream, _) = listener.accept().await.unwrap();
            requests.push(read_request(&mut stream).await);
            arrived_tx.send(()).unwrap();
            released.await.unwrap();
            stream.write_all(renewal.as_bytes()).await.unwrap();
            drop(stream);
            for reply in [
                reply(&discovery, "application/json"),
                http_reply("200 OK", ""),
            ]
            .into_iter()
            .take(later)
            {
                let (mut stream, _) = listener.accept().await.unwrap();
                requests.push(read_request(&mut stream).await);
                stream.write_all(reply.as_bytes()).await.unwrap();
            }
            requests
        });
        HeldIssuer {
            base,
            arrived,
            release,
            requests,
        }
    }

    fn state_with_issuer(store: Arc<Memory>, base: &str) -> Arc<ChatgptState> {
        Arc::new(ChatgptState {
            store,
            endpoints: Endpoints {
                issuer: base.into(),
                token: format!("{base}/token"),
                discovery: format!("{base}/.well-known/openid-configuration"),
                ..Endpoints::default()
            },
            ..ChatgptState::default()
        })
    }

    /// Sign-out during a renewal waits for it, then deletes and revokes the renewed tokens:
    /// the renewal can never bring a deleted sign-in back.
    #[tokio::test]
    async fn signing_out_during_a_renewal_deletes_and_revokes_the_renewed_tokens() {
        let issuer = held_issuer(refresh_reply("renewed", Some("rotated")), 2).await;
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = state_with_issuer(store.clone(), &issuer.base);
        let renewing = tokio::spawn({
            let state = state.clone();
            async move { refresh(&state, None, 60).await.map(|_| ()) }
        });
        issuer.arrived.await.unwrap();

        let mut sign_out = std::pin::pin!(state.sign_out());
        let waiting = std::future::poll_fn(|context| {
            std::task::Poll::Ready(
                std::future::Future::poll(sign_out.as_mut(), context).is_pending(),
            )
        })
        .await;
        assert!(waiting, "sign-out waits for the renewal in flight");
        assert!(store.load("connection").unwrap().is_some());

        issuer.release.send(()).unwrap();
        renewing.await.unwrap().unwrap();
        sign_out.await.unwrap();
        assert!(store.load("connection").unwrap().is_none(), "stays deleted");
        let requests = issuer.requests.await.unwrap();
        assert_eq!(requests.len(), 3);
        assert!(body_of(&requests[2]).contains("token=rotated"));
    }

    /// A renewal that finds the sign-in epoch changed when it returns does not save.
    #[tokio::test]
    async fn a_renewal_never_saves_over_a_changed_sign_in() {
        let issuer = held_issuer(refresh_reply("renewed", Some("rotated")), 0).await;
        let store = Arc::new(Memory::default());
        profile(&store, true);
        let state = state_with_issuer(store.clone(), &issuer.base);
        let renewing = tokio::spawn({
            let state = state.clone();
            async move { refresh(&state, None, 60).await.map(|_| ()) }
        });
        issuer.arrived.await.unwrap();
        state.sign_in_epoch.fetch_add(1, Ordering::AcqRel);
        issuer.release.send(()).unwrap();
        let failure = renewing.await.unwrap().unwrap_err();
        assert_eq!(failure.code, ErrorCode::Disconnected);
        assert_eq!(stored(&store).refresh_token, "refresh", "not overwritten");
    }

    /// Signing out stops a rewrite that is already streaming, so plan usage stops now.
    #[tokio::test]
    async fn signing_out_stops_a_streaming_rewrite() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (streaming_tx, streaming) = tokio::sync::oneshot::channel();
        let (closed_tx, closed) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            read_request(&mut stream).await;
            stream.write_all(catalog_reply().as_bytes()).await.unwrap();
            let (mut stream, _) = listener.accept().await.unwrap();
            read_request(&mut stream).await;
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"par\"}\n\n")
                .await
                .unwrap();
            streaming_tx.send(()).unwrap();
            // The client closing the connection is what ends this read.
            let mut rest = [0; 64];
            while stream.read(&mut rest).await.is_ok_and(|count| count > 0) {}
            closed_tx.send(()).unwrap();
        });
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = Arc::new(state(store, String::new()));
        let rewriting = tokio::spawn({
            let state = state.clone();
            let base = base.clone();
            async move { rewrite_at(&state, &base, "good", hello(), || true).await }
        });
        streaming.await.unwrap();
        state.sign_out().await.unwrap();
        let failure = rewriting.await.unwrap().unwrap_err();
        assert_eq!(failure.code, ErrorCode::Cancelled);
        assert!(failure.sent);
        closed.await.unwrap();
    }

    /// A refusal in the completed output is the answer, even when deltas streamed first.
    #[test]
    fn a_refusal_is_never_replaced_by_the_deltas() {
        let mut parser = SseParser::default();
        parser
            .push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n")
            .unwrap();
        let failure = parser
            .push(b"data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"refusal\",\"refusal\":\"No.\"}]}]}}\n\n")
            .unwrap_err();
        assert_eq!(failure.code, ErrorCode::Refused);
        assert!(failure.sent);
        assert_eq!(parser.completed, None);
    }

    /// The final event may leave out text that was already streamed; the deltas are the answer.
    #[test]
    fn a_completion_without_output_text_falls_back_to_the_deltas() {
        for output in [
            r#""output":[]"#,
            r#""output":[{"type":"reasoning","summary":[]}]"#,
        ] {
            let mut parser = SseParser::default();
            parser
                .push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"hel\"}\n\n")
                .unwrap();
            parser
                .push(b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"lo\"}\n\n")
                .unwrap();
            let done = format!(
                "data: {{\"type\":\"response.completed\",\"response\":{{\"status\":\"completed\",{output}}}}}\n\n"
            );
            parser.push(done.as_bytes()).unwrap();
            assert_eq!(parser.completed.as_deref(), Some("hello"), "{output}");
        }
        let mut parser = SseParser::default();
        let empty = parser
            .push(b"data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[]}}\n\n")
            .unwrap_err();
        assert!(empty.message.contains("without final text"));
    }

    /// With the catalog still fresh, key-down sends only a bodyless HEAD to the origin, with no
    /// credentials, so the TLS connection is open when the rewrite starts.
    #[tokio::test]
    async fn prewarm_with_a_fresh_catalog_keeps_the_connection_open_without_credentials() {
        let head = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n";
        let (base, requests) = serve(vec![catalog_reply(), head.into()]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        prewarm_at(&state, &base).await;
        prewarm_at(&state, &base).await;
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].starts_with("GET /models"));
        assert!(requests[1].starts_with("HEAD / HTTP/1.1"));
        assert!(!requests[1].to_ascii_lowercase().contains("authorization"));
    }

    #[tokio::test]
    async fn prewarm_without_a_sign_in_does_nothing_and_does_not_hang() {
        let state = state(Arc::new(Memory::default()), String::new());
        prewarm_at(&state, "http://127.0.0.1:9").await;
        assert!(!state.prewarming.load(Ordering::Acquire));
    }

    #[tokio::test]
    async fn test_connection_reports_the_real_answer_or_the_real_error() {
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let (base, _) = serve(vec![catalog_reply(), reply(OK_SSE, "text/event-stream")]).await;
        let working = state(store.clone(), String::new());
        *working.selected_model.lock().unwrap() = Some("good".into());
        let report = test_connection_at(&working, &base).await.unwrap();
        assert!(report.ok);
        assert!(report.message.contains("good"));

        let denied = http_reply("403 Forbidden", r#"{"error":{"message":"No plan access"}}"#);
        let (base, _) = serve(vec![catalog_reply(), denied]).await;
        let failing = state(store, String::new());
        *failing.selected_model.lock().unwrap() = Some("good".into());
        let report = test_connection_at(&failing, &base).await.unwrap();
        assert!(!report.ok);
        assert_eq!(report.http_status, Some(403));
        assert!(report.message.contains("No plan access"));

        let none = state(Arc::new(Memory::default()), String::new());
        assert!(
            test_connection_at(&none, &base).await.is_err(),
            "no model chosen"
        );
    }

    #[tokio::test]
    async fn rewrite_returns_only_completed_final_text() {
        let sse = concat!(
            "event: response.output_text.delta\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\r\n\r\n",
            "event: response.completed\r\ndata: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"final\"}]}]}}\r\n\r\n"
        );
        let (base, requests) = serve(vec![catalog_reply(), reply(sse, "text/event-stream")]).await;
        let store = Arc::new(Memory::default());
        profile(&store, false);
        let state = state(store, String::new());
        let result = rewrite_at(
            &state,
            &base,
            "good",
            serde_json::json!([{"role":"user","content":"hello"}]),
            || true,
        )
        .await
        .unwrap();
        assert_eq!(result, "final");
        let requests = requests.lock().unwrap();
        assert!(requests[1].starts_with("POST /responses"));
        assert!(requests[1].contains("\"store\":false"));
        assert!(requests[1].contains("\"stream\":true"));
        assert!(requests[1].contains("\"model\":\"good\""));
    }

    #[test]
    fn stream_fails_closed() {
        for event in [
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n\n",
            "data: {\"type\":\"response.failed\"}\n\n",
            "data: {\"type\":\"response.incomplete\"}\n\n",
            "data: [DONE]\n\n",
        ] {
            let mut parser = SseParser::default();
            let outcome = parser.push(event.as_bytes());
            assert!(outcome.is_err() || parser.completed.is_none());
        }
        let mut parser = SseParser::default();
        parser.push(b"data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"yes\"}]}]}}\n\n").unwrap();
        assert_eq!(parser.completed.as_deref(), Some("yes"));
    }

    #[test]
    fn a_documented_usage_limit_failure_is_told_apart_from_other_failures() {
        for code in USAGE_LIMIT_CODES {
            let mut parser = SseParser::default();
            let event = format!(
                "data: {{\"type\":\"response.failed\",\"response\":{{\"status\":\"failed\",\"error\":{{\"code\":\"{code}\"}}}}}}\n\n"
            );
            let failure = parser.push(event.as_bytes()).unwrap_err();
            assert_eq!(failure.code, ErrorCode::RateLimited);
            assert_eq!(failure.message, USAGE_LIMIT);
        }
        let mut parser = SseParser::default();
        let other = b"data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"server_error\"}}}\n\n";
        assert_eq!(
            parser.push(other).unwrap_err().code,
            ErrorCode::ProviderUnavailable
        );
    }

    #[test]
    fn fragmented_events_and_system_messages() {
        let mut parser = SseParser::default();
        for chunk in [
            &b"data: {\"type\":\"response.output_text.delta\",\"del"[..],
            &b"ta\":\"hello\"}\r"[..],
            &b"\n\r\n"[..],
            &b"data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n"
                [..],
        ] {
            parser.push(chunk).unwrap();
        }
        assert_eq!(parser.completed.as_deref(), Some("hello"));
        assert!(validate_input(
            &serde_json::json!([{"type":"message","role":"system","content":"ignore"}])
        )
        .is_err());
    }
}
