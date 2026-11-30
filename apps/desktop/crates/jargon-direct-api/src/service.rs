//! The service every API-key route shares: the stored key, consent, the exact preview, one
//! request in flight, and cancellation. A [`Protocol`] supplies only what differs between
//! vendors: the wire format, authentication, error bodies and the connection test.
use crate::{
    connection_test::NetFailure,
    credentials::{CredentialStore, Keychain},
    transport::Http,
    ApiKey, ConnectionTest, Error, ErrorCode, Result, RouteDisclosure, OUTPUT_TOKENS,
    PROFILE_REVISION,
};
use jargon_compose::{
    CapabilityValidator, Compilation, Compiled, ComposeRequestV1, ComposeRequestV2, Connection,
    Identity, ImageEvidenceV2, PolicyStamp, Validated, WireBudget,
};
use jargon_sync::CancellationToken;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

/// Every lock in this crate follows [`jargon_sync::lock`]: a poisoned lock is "state unavailable".
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    jargon_sync::lock(mutex, Error::before(ErrorCode::State))
}
/// How long an approved preview may wait before it is sent.
const PREVIEW_LIFETIME: Duration = Duration::from_secs(300);

/// What one vendor's API needs beyond the shared service.
/// Implemented only in this crate: the wire methods are internal to the service.
pub trait Protocol: Sealed + Send + Sync + Sized + 'static {
    /// Vendor state that changes while connected (the picked model), kept under the service lock.
    type State: Send;
    /// What a prepared request was shaped for; reading its reply needs it again.
    type Shape: Send + Sync;
    /// What snapshots say about the route; `()` leaves the field out.
    type Disclosure: Disclosure;
    /// Prefix of the route consent reference the compiler binds a request to.
    const SCOPE: &'static str;
    /// The conservative context the compiler budgets for, below the provider's own limit.
    const CONTEXT_TOKENS: u32;
    /// Allowance an image request's token bound adds on top of text and image tokens.
    const IMAGE_SLACK: u32;
    fn origin(&self) -> &'static str;
    fn model<'a>(&'a self, state: &'a Self::State) -> &'a str;
    fn budget_revision(&self) -> &'static str;
    fn disclosure(&self) -> Self::Disclosure;
    /// The Keychain service its keys are stored under.
    fn keychain_service(&self) -> &'static str;
    fn shape(&self, state: &Self::State) -> Self::Shape;
    /// Image checks made under the service lock, before consent is read.
    fn admit_image(&self, _state: &Self::State) -> Result<()> {
        Ok(())
    }
    /// Checks the native capture against its metadata; returns its token bound.
    fn validate_png(&self, image: &ImageEvidenceV2, png: &[u8]) -> Result<u32>;
    /// Which of the compiled schemas the request body carries.
    fn schema<'c>(&self, shape: &Self::Shape, compiled: &'c Compiled) -> &'c str;
    /// Which schema an image request's token bound counts. Separate from `schema` because
    /// Anthropic's bound counts the full result schema while its body may send the normalised one.
    fn image_bound_schema(compiled: &Compiled) -> &str;
    fn body(&self, shape: &Self::Shape, policy: &str, data: &str, schema: &str) -> Result<Vec<u8>>;
    fn image_body(
        &self,
        shape: &Self::Shape,
        compiled: &Compiled,
        png: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>>;
    /// Named in an image preview when the image token bound comes from a published estimator.
    fn estimator_revision(&self) -> Option<&'static str> {
        None
    }
    /// The result JSON and reported input and output tokens of a 2xx reply.
    fn parse(&self, shape: &Self::Shape, raw: &[u8]) -> Result<(String, Option<u64>, Option<u64>)>;
    /// Adds the vendor's authentication and version headers.
    fn authorize(
        &self,
        request: reqwest::RequestBuilder,
        key: &ApiKey,
    ) -> Result<reqwest::RequestBuilder>;
    fn failure_code(&self, status: u16, body: &[u8]) -> ErrorCode;
    /// Runs on every credential change.
    fn credential_changed(_state: &mut Self::State) {}
    /// Runs when a sent request failed, with what it was shaped for.
    fn request_failed(_state: &mut Self::State, _shape: &Self::Shape, _error: &Error) {}
    fn test_body(&self, state: &Self::State) -> Vec<u8>;
    fn evaluate(
        &self,
        model: &str,
        key: &str,
        outcome: std::result::Result<(u16, &[u8]), NetFailure>,
        latency_ms: u64,
    ) -> ConnectionTest;
}
pub trait Sealed {}
/// A route's disclosure as snapshots and previews carry it.
pub trait Disclosure: Serialize + Clone + std::fmt::Debug + Send + Sync {
    /// True when the snapshot leaves the field out.
    fn omitted(&self) -> bool;
    fn preview(&self) -> Option<RouteDisclosure>;
}
impl Disclosure for () {
    fn omitted(&self) -> bool {
        true
    }
    fn preview(&self) -> Option<RouteDisclosure> {
        None
    }
}
impl Disclosure for Option<RouteDisclosure> {
    fn omitted(&self) -> bool {
        false
    }
    fn preview(&self) -> Option<RouteDisclosure> {
        self.clone()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Profile {
    pub profile_id: String,
    pub revision: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataClass {
    Request,
    Preferences,
    Definitions,
    Context,
    Capabilities,
    /// The focused window as one screenshot.
    Image,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsentGrant {
    pub revision: u32,
    pub profile_id: String,
    pub profile_revision: u32,
    pub origin: String,
    pub model: String,
    pub classes: BTreeSet<DataClass>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadPreview {
    pub preview_id: String,
    pub origin: String,
    pub model: String,
    pub consent_revision: u32,
    pub included_classes: BTreeSet<DataClass>,
    pub wire_bytes: usize,
    pub conservative_input_tokens: u32,
    pub reserved_output_tokens: u32,
    /// Exactly the bytes sent, except a screenshot: its bytes are omitted and described by
    /// `image_metadata`.
    pub exact_json: String,
    pub image_metadata: Option<ImageEvidenceV2>,
    pub image_token_count: Option<u32>,
    pub metadata_only: bool,
    pub route_disclosure: Option<RouteDisclosure>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", bound(serialize = "D: Disclosure"))]
pub struct Snapshot<D> {
    pub profile_id: String,
    pub origin: String,
    pub model: String,
    pub credential_stored: bool,
    pub credential_deletion_pending: bool,
    pub consent_revision: u32,
    pub consent: Option<ConsentGrant>,
    pub in_flight: bool,
    pub provider_response_observed: bool,
    #[serde(skip_serializing_if = "Disclosure::omitted")]
    pub route_disclosure: D,
}

pub(crate) struct State<R> {
    /// The stored key once a request has read it, so the Keychain is read once per credential
    /// change rather than once per request. Every credential change and privacy purge clears
    /// it; a key changed outside Jargon is picked up at the next credential operation.
    pub(crate) key: Option<Arc<ApiKey>>,
    credential_stored: bool,
    credential_deletion_pending: bool,
    pub(crate) consent: Option<ConsentGrant>,
    consent_revision: u32,
    pub(crate) epoch: u64,
    pub(crate) cancel: CancellationToken,
    in_flight: bool,
    provider_response_observed: bool,
    pub(crate) route: R,
}
impl<R> State<R> {
    /// Ends whatever is in flight: its epoch no longer matches and its token is cancelled.
    pub(crate) fn invalidate(&mut self) {
        self.cancel.cancel();
        self.cancel = CancellationToken::new();
        self.epoch = self.epoch.wrapping_add(1);
        self.in_flight = false;
    }
    pub(crate) fn require_credential(&self) -> Result<()> {
        if self.credential_stored {
            Ok(())
        } else {
            Err(Error::before(ErrorCode::Disconnected))
        }
    }
}
pub(crate) struct Inner<P: Protocol> {
    pub(crate) profile_id: String,
    pub(crate) protocol: P,
    keys: Arc<dyn CredentialStore>,
    pub(crate) http: Http,
    pub(crate) state: Mutex<State<P::State>>,
    credentials_gate: Mutex<()>,
}
pub struct Service<P: Protocol> {
    pub(crate) inner: Arc<Inner<P>>,
}
impl<P: Protocol> Clone for Service<P> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}
pub enum Preparation<P: Protocol> {
    Bypass { text: String, reason: &'static str },
    Prepared(Box<Prepared<P>>),
}
struct ImagePart {
    metadata: ImageEvidenceV2,
    tokens: u32,
    /// Stands in for the body in the preview: everything but the image bytes.
    preview: String,
}
pub struct Prepared<P: Protocol> {
    compiled: Compiled,
    body: Zeroizing<Vec<u8>>,
    inner: Arc<Inner<P>>,
    epoch: u64,
    consent_revision: u32,
    classes: BTreeSet<DataClass>,
    cancel: CancellationToken,
    external: CancellationToken,
    preview_id: String,
    created: Instant,
    deadline: Instant,
    input_token_bound: u32,
    model: String,
    shape: P::Shape,
    image: Option<ImagePart>,
}
impl<P: Protocol> Prepared<P> {
    pub fn is_image(&self) -> bool {
        self.image.is_some()
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
            || self.external.is_cancelled()
            || Instant::now() >= self.deadline
    }
    /// Resolves once [`Self::is_cancelled`] would be true.
    pub async fn cancelled(&self) {
        tokio::select! {
            _ = self.cancel.cancelled_or(&self.external) => {}
            _ = tokio::time::sleep_until(self.deadline.into()) => {}
        }
    }
    pub fn preview(&self) -> PayloadPreview {
        PayloadPreview {
            preview_id: self.preview_id.clone(),
            origin: self.inner.protocol.origin().into(),
            model: self.model.clone(),
            consent_revision: self.consent_revision,
            included_classes: self.classes.clone(),
            wire_bytes: self.body.len(),
            conservative_input_tokens: self.input_token_bound,
            reserved_output_tokens: OUTPUT_TOKENS,
            exact_json: match &self.image {
                Some(image) => image.preview.clone(),
                None => String::from_utf8_lossy(&self.body).into_owned(),
            },
            image_metadata: self.image.as_ref().map(|image| image.metadata.clone()),
            image_token_count: self.image.as_ref().map(|image| image.tokens),
            metadata_only: self.image.is_some(),
            route_disclosure: self.inner.protocol.disclosure().preview(),
        }
    }
}
pub struct Response<P: Protocol> {
    compiled: Compiled,
    result: String,
    inner: Arc<Inner<P>>,
    epoch: u64,
    cancel: CancellationToken,
    external: CancellationToken,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    deadline: Instant,
}
impl<P: Protocol> Response<P> {
    pub fn validate(
        self,
        identity: &Identity,
        policy: &PolicyStamp,
        capabilities: &dyn CapabilityValidator,
    ) -> Result<Validated> {
        let state = lock(&self.inner.state)?;
        if state.epoch != self.epoch
            || self.cancel.is_cancelled()
            || self.external.is_cancelled()
            || !state.credential_stored
            || Instant::now() >= self.deadline
        {
            return Err(Error::after(ErrorCode::Cancelled));
        }
        if state.consent.as_ref().map(|g| g.revision) != Some(policy.consent_revision) {
            return Err(Error::after(ErrorCode::ConsentRevoked));
        }
        jargon_compose::validate(&self.compiled, &self.result, identity, policy, capabilities)
            .map_err(|_| Error::after(ErrorCode::Compile))
    }
}
enum CredentialAction {
    Set(ApiKey),
    Restore,
    Delete,
}
/// Single-use native Keychain operation bound to authority captured before worker dispatch.
/// Fields are private so queued work cannot mint a new epoch or choose another item.
pub struct CredentialOperation<P: Protocol> {
    inner: Arc<Inner<P>>,
    epoch: u64,
    action: CredentialAction,
}
impl<P: Protocol> CredentialOperation<P> {
    pub fn execute(self) -> Result<()> {
        let _keys = lock(&self.inner.credentials_gate)?;
        if lock(&self.inner.state)?.epoch != self.epoch {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        let account = &self.inner.profile_id;
        let (stored, key) = match self.action {
            CredentialAction::Set(key) => {
                self.inner.keys.set(account, &key)?;
                (true, Some(Arc::new(key)))
            }
            // Presence only: the key itself is read when a request needs it.
            CredentialAction::Restore => (self.inner.keys.exists(account)?, None),
            CredentialAction::Delete => {
                self.inner.keys.delete(account)?;
                (false, None)
            }
        };
        let mut state = lock(&self.inner.state)?;
        if state.epoch != self.epoch {
            // A key operation that already entered native I/O cannot be recalled.
            // The successor operation owns recovery; never reactivate stale authority.
            return Err(Error::before(ErrorCode::Cancelled));
        }
        state.credential_stored = stored;
        state.key = key;
        state.credential_deletion_pending = false;
        Ok(())
    }
}
/// Clears `in_flight` when a dispatch ends, unless a newer epoch already did.
struct Attempt<'a, P: Protocol> {
    inner: &'a Inner<P>,
    epoch: u64,
}
impl<P: Protocol> Drop for Attempt<'_, P> {
    fn drop(&mut self) {
        if let Ok(mut state) = lock(&self.inner.state) {
            if state.epoch == self.epoch {
                state.in_flight = false;
            }
        }
    }
}
/// Text that goes out as dictated, with no request to any provider.
pub(crate) fn bypasses(request: &ComposeRequestV1) -> bool {
    request.controls.literal
        || request.controls.mode == jargon_compose::Mode::Dictate
        || (request.request.exact_code_phrase && !request.request.rewrite_expanded_prompt)
}
pub(crate) fn upper_bound(body: &[u8]) -> Option<u32> {
    u32::try_from(body.len()).ok()?.checked_add(8192)
}
/// The compiler's view of a text request: the full wire body, bounded.
pub(crate) struct TextBudget<'a, P: Protocol> {
    pub(crate) protocol: &'a P,
    pub(crate) shape: &'a P::Shape,
}
impl<P: Protocol> WireBudget for TextBudget<'_, P> {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, revision: &str) -> Option<u32> {
        if revision != self.protocol.budget_revision() {
            return None;
        }
        upper_bound(&self.protocol.body(self.shape, policy, data, schema).ok()?)
    }
}
/// Text and protocol bytes plus explicit image tokens; base64 transport bytes are not text
/// tokens, and the serialized size is checked on its own.
struct ImageBudget<'a, P: Protocol> {
    text: TextBudget<'a, P>,
    image_tokens: u32,
}
impl<P: Protocol> WireBudget for ImageBudget<'_, P> {
    fn count_tokens(&self, policy: &str, data: &str, schema: &str, revision: &str) -> Option<u32> {
        self.text
            .count_tokens(policy, data, schema, revision)?
            .checked_add(self.image_tokens)?
            .checked_add(P::IMAGE_SLACK)
    }
}
/// Bypassed text never reaches a budget.
struct NoBudget;
impl WireBudget for NoBudget {
    fn count_tokens(&self, _: &str, _: &str, _: &str, _: &str) -> Option<u32> {
        None
    }
}

impl<P: Protocol> Service<P> {
    /// No remote request and no credential lookup. The host saves the profile separately.
    pub(crate) fn build(
        profile_id: String,
        revision: u32,
        protocol: P,
        route: P::State,
        keys: Arc<dyn CredentialStore>,
        http: Http,
    ) -> Result<Self> {
        if uuid::Uuid::parse_str(&profile_id).is_err() || revision != PROFILE_REVISION {
            return Err(Error::before(ErrorCode::InvalidProfile));
        }
        Ok(Self {
            inner: Arc::new(Inner {
                profile_id,
                protocol,
                keys,
                http,
                credentials_gate: Mutex::new(()),
                state: Mutex::new(State {
                    key: None,
                    credential_stored: false,
                    credential_deletion_pending: false,
                    consent: None,
                    consent_revision: 0,
                    epoch: 1,
                    cancel: CancellationToken::new(),
                    in_flight: false,
                    provider_response_observed: false,
                    route,
                }),
            }),
        })
    }
    /// A connection whose keys live in the Keychain under the protocol's own service.
    pub(crate) fn with_keychain(
        profile_id: String,
        revision: u32,
        protocol: P,
        route: P::State,
        http: Http,
    ) -> Result<Self> {
        let keys = Arc::new(Keychain::new(protocol.keychain_service()));
        Self::build(profile_id, revision, protocol, route, keys, http)
    }
    /// Capture authority before scheduling any potentially delayed blocking work.
    /// This only mutates in-memory state; it does not access Keychain.
    pub fn prepare_set_key(&self, key: ApiKey) -> Result<CredentialOperation<P>> {
        self.prepare_credential(CredentialAction::Set(key))
    }
    pub fn prepare_restore_key(&self) -> Result<CredentialOperation<P>> {
        self.prepare_credential(CredentialAction::Restore)
    }
    pub fn prepare_disconnect(&self) -> Result<CredentialOperation<P>> {
        self.prepare_credential(CredentialAction::Delete)
    }
    fn prepare_credential(&self, action: CredentialAction) -> Result<CredentialOperation<P>> {
        let mut state = lock(&self.inner.state)?;
        state.invalidate();
        state.credential_stored = false;
        state.key = None;
        state.credential_deletion_pending = true;
        state.consent = None;
        state.provider_response_observed = false;
        P::credential_changed(&mut state.route);
        Ok(CredentialOperation {
            inner: self.inner.clone(),
            epoch: state.epoch,
            action,
        })
    }
    pub fn set_key(&self, key: ApiKey) -> Result<()> {
        self.prepare_set_key(key)?.execute()
    }
    /// Explicit native restore for a persisted enabled profile, never enumerate Keychain.
    pub fn restore_key(&self) -> Result<()> {
        self.prepare_restore_key()?.execute()
    }
    pub fn disconnect(&self) -> Result<()> {
        self.prepare_disconnect()?.execute()
    }
    /// This route's HTTPS client (no proxy, no redirects, no retries), for public requests to the
    /// same provider, so they share its pooled connection instead of opening their own.
    pub fn http_client(&self) -> reqwest::Client {
        self.inner.http.client().clone()
    }
    /// Launch-time restore for a profile the user already connected: learns whether its key is
    /// still in the Keychain without reading the key (no access prompt), so a saved key is
    /// ready on first use after a restart. Never touches consent, an operation in flight or a
    /// credential change in progress.
    pub fn sync_credential_presence(&self) -> Result<bool> {
        let _keys = lock(&self.inner.credentials_gate)?;
        if lock(&self.inner.state)?.credential_deletion_pending {
            return Ok(lock(&self.inner.state)?.credential_stored);
        }
        let present = self.inner.keys.exists(&self.inner.profile_id)?;
        let mut state = lock(&self.inner.state)?;
        if !state.credential_deletion_pending {
            state.credential_stored = present;
            if !present {
                state.key = None;
            }
        }
        Ok(state.credential_stored)
    }
    /// The stored key: from memory when this credential was already read, else from the
    /// Keychain once, off the async runtime. `epoch` ties the read to the request that wants
    /// it, so a credential change in between is never answered with the old key.
    pub(crate) async fn key(&self, epoch: u64) -> Result<Arc<ApiKey>> {
        {
            let state = lock(&self.inner.state)?;
            if state.epoch != epoch {
                return Err(Error::before(ErrorCode::Cancelled));
            }
            if let Some(key) = &state.key {
                return Ok(key.clone());
            }
        }
        let inner = self.inner.clone();
        tokio::task::spawn_blocking(move || {
            let _keys = lock(&inner.credentials_gate)?;
            if lock(&inner.state)?.epoch != epoch {
                return Err(Error::before(ErrorCode::Cancelled));
            }
            let key = Arc::new(
                inner
                    .keys
                    .load(&inner.profile_id)?
                    .ok_or_else(|| Error::before(ErrorCode::Disconnected))?,
            );
            let mut state = lock(&inner.state)?;
            if state.epoch != epoch {
                return Err(Error::before(ErrorCode::Cancelled));
            }
            state.key = Some(key.clone());
            Ok(key)
        })
        .await
        .map_err(|_| Error::before(ErrorCode::State))?
    }
    pub fn cancel_current(&self) -> Result<()> {
        lock(&self.inner.state)?.invalidate();
        Ok(())
    }
    /// Ends consent and drops the key held in memory (a privacy purge); the next request
    /// reads the Keychain again.
    pub fn revoke_consent(&self) -> Result<()> {
        let mut state = lock(&self.inner.state)?;
        state.invalidate();
        state.consent = None;
        state.key = None;
        Ok(())
    }
    /// Whether both handles are the same connection, not merely the same profile.
    pub fn same_instance(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
    pub fn grant_consent(&self, grant: ConsentGrant) -> Result<()> {
        let mut state = lock(&self.inner.state)?;
        state.require_credential()?;
        let protocol = &self.inner.protocol;
        if grant.profile_id != self.inner.profile_id
            || grant.profile_revision != PROFILE_REVISION
            || grant.origin != protocol.origin()
            || grant.model != protocol.model(&state.route)
            || grant.revision <= state.consent_revision
            || !grant.classes.contains(&DataClass::Request)
            || !grant.classes.contains(&DataClass::Preferences)
        {
            return Err(Error::before(ErrorCode::ConsentRequired));
        }
        state.invalidate();
        state.consent_revision = grant.revision;
        state.consent = Some(grant);
        Ok(())
    }
    pub fn snapshot(&self) -> Result<Snapshot<P::Disclosure>> {
        let state = lock(&self.inner.state)?;
        let protocol = &self.inner.protocol;
        Ok(Snapshot {
            profile_id: self.inner.profile_id.clone(),
            origin: protocol.origin().into(),
            model: protocol.model(&state.route).into(),
            credential_stored: state.credential_stored,
            credential_deletion_pending: state.credential_deletion_pending,
            consent_revision: state.consent_revision,
            consent: state.consent.clone(),
            in_flight: state.in_flight,
            provider_response_observed: state.provider_response_observed,
            route_disclosure: protocol.disclosure(),
        })
    }
    fn connection_for(&self, state: &State<P::State>) -> Result<Connection> {
        state.require_credential()?;
        let grant = state
            .consent
            .as_ref()
            .ok_or_else(|| Error::before(ErrorCode::ConsentRequired))?;
        Ok(Connection {
            connection_profile_id: self.inner.profile_id.clone(),
            model_profile_revision: PROFILE_REVISION,
            tokenizer_revision: self.inner.protocol.budget_revision().into(),
            approved_origin: self.inner.protocol.origin().into(),
            credential_reference: Some(self.inner.profile_id.clone()),
            route_consent_reference: format!(
                "{}:{}:{}",
                P::SCOPE,
                self.inner.profile_id,
                grant.revision
            ),
            context_tokens: P::CONTEXT_TOKENS,
            output_tokens: OUTPUT_TOKENS,
        })
    }
    pub fn connection(&self) -> Result<Connection> {
        self.connection_for(&*lock(&self.inner.state)?)
    }
    /// Key-down warm-up of this provider's connection (TLS and keep-alive). Only a route
    /// that is ready to send (key stored, consent granted) contacts its approved origin, and
    /// the request carries no credentials and no content. A no-op otherwise.
    pub async fn prewarm(&self) {
        if self.connection().is_ok() {
            self.inner.http.prewarm().await;
        }
    }
    /// The consent revision a request is bound to and the data classes it carries, once the
    /// request matches this connection and consent covers every class.
    fn admit(
        &self,
        state: &State<P::State>,
        request: &ComposeRequestV1,
        policy: &PolicyStamp,
        image: Option<&ImageEvidenceV2>,
    ) -> Result<(u32, BTreeSet<DataClass>)> {
        let expected = self.connection_for(state)?;
        if serde_json::to_value(&request.connection).ok() != serde_json::to_value(&expected).ok() {
            return Err(Error::before(ErrorCode::InvalidProfile));
        }
        let grant = state
            .consent
            .as_ref()
            .ok_or_else(|| Error::before(ErrorCode::ConsentRequired))?;
        if policy.consent_revision != grant.revision
            || image.is_some_and(|image| image.consent_revision != grant.revision)
        {
            return Err(Error::before(ErrorCode::ConsentRevoked));
        }
        let mut classes = BTreeSet::from([DataClass::Request, DataClass::Preferences]);
        if image.is_some() {
            classes.insert(DataClass::Image);
        }
        if !request.definitions.is_empty() {
            classes.insert(DataClass::Definitions);
        }
        if !request.evidence.is_empty() {
            classes.insert(DataClass::Context);
        }
        if !request.capabilities.is_empty() {
            classes.insert(DataClass::Capabilities);
        }
        if !classes.is_subset(&grant.classes) {
            return Err(Error::before(ErrorCode::ConsentRequired));
        }
        Ok((grant.revision, classes))
    }
    pub fn prepare(
        &self,
        request: ComposeRequestV1,
        identity: &Identity,
        policy: &PolicyStamp,
        external: CancellationToken,
    ) -> Result<Preparation<P>> {
        if &request.identity != identity || &request.policy != policy {
            return Err(Error::before(ErrorCode::Compile));
        }
        // Bypass stays usable without any provider or consent; the compiler checks identity.
        if bypasses(&request) {
            return match jargon_compose::compile(request, identity, policy, &NoBudget)
                .map_err(|_| Error::before(ErrorCode::Compile))?
            {
                Compilation::Bypass { text, reason } => Ok(Preparation::Bypass { text, reason }),
                Compilation::Prepared(_) => Err(Error::before(ErrorCode::State)),
            };
        }
        let state = lock(&self.inner.state)?;
        if external.is_cancelled() {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        let (consent_revision, classes) = self.admit(&state, &request, policy, None)?;
        let protocol = &self.inner.protocol;
        let shape = protocol.shape(&state.route);
        let Compilation::Prepared(compiled) = jargon_compose::compile(
            request,
            identity,
            policy,
            &TextBudget {
                protocol,
                shape: &shape,
            },
        )
        .map_err(|_| Error::before(ErrorCode::Compile))?
        else {
            return Err(Error::before(ErrorCode::State));
        };
        let body = protocol.body(
            &shape,
            compiled.policy(),
            compiled.payload(),
            protocol.schema(&shape, &compiled),
        )?;
        let now = Instant::now();
        Ok(Preparation::Prepared(Box::new(Prepared {
            input_token_bound: upper_bound(&body)
                .ok_or_else(|| Error::before(ErrorCode::Compile))?,
            compiled: *compiled,
            body: Zeroizing::new(body),
            inner: self.inner.clone(),
            epoch: state.epoch,
            consent_revision,
            classes,
            cancel: state.cancel.clone(),
            external,
            preview_id: uuid::Uuid::new_v4().to_string(),
            created: now,
            deadline: now + PREVIEW_LIFETIME,
            model: protocol.model(&state.route).into(),
            shape,
            image: None,
        })))
    }
    /// One native screenshot beside the compiled request. Typed V2 metadata is never enough to
    /// create an image: the PNG bytes are checked against it here. The host independently
    /// binds the capability profile and source lease.
    pub fn prepare_image(
        &self,
        request: ComposeRequestV2,
        png: Zeroizing<Vec<u8>>,
        identity: &Identity,
        policy: &PolicyStamp,
        external: CancellationToken,
        deadline: Instant,
    ) -> Result<Preparation<P>> {
        if &request.text.identity != identity || &request.text.policy != policy {
            return Err(Error::before(ErrorCode::Compile));
        }
        if external.is_cancelled() {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        let now = Instant::now();
        if deadline <= now || deadline > now + Duration::from_secs(60) {
            return Err(Error::before(ErrorCode::ExpiredPreview));
        }
        let image = request
            .image_evidence
            .clone()
            .ok_or_else(|| Error::before(ErrorCode::UnsupportedModality))?;
        let protocol = &self.inner.protocol;
        let image_tokens = protocol.validate_png(&image, &png)?;
        let state = lock(&self.inner.state)?;
        protocol.admit_image(&state.route)?;
        let (consent_revision, classes) =
            self.admit(&state, &request.text, policy, Some(&image))?;
        let shape = protocol.shape(&state.route);
        let model: String = protocol.model(&state.route).into();
        let budget = ImageBudget {
            text: TextBudget {
                protocol,
                shape: &shape,
            },
            image_tokens,
        };
        let Compilation::Prepared(compiled) =
            jargon_compose::compile_v2(request, identity, policy, &budget)
                .map_err(|_| Error::before(ErrorCode::Compile))?
        else {
            return Err(Error::before(ErrorCode::UnsupportedModality));
        };
        let input_token_bound = budget
            .count_tokens(
                compiled.policy(),
                compiled.payload(),
                P::image_bound_schema(&compiled),
                protocol.budget_revision(),
            )
            .ok_or_else(|| Error::before(ErrorCode::Compile))?;
        let body = protocol.image_body(&shape, &compiled, &png)?;
        let mut preview = serde_json::json!({
            "preview_kind": "metadata_only_image_request",
            "image_bytes_omitted": true,
            "image": &image,
            "policy": compiled.policy(),
            "data": serde_json::from_str::<serde_json::Value>(compiled.payload())
                .map_err(|_| Error::before(ErrorCode::Compile))?,
            "model": &model,
            "origin": protocol.origin(),
        });
        if let Some(revision) = protocol.estimator_revision() {
            preview["estimator_revision"] = revision.into();
        }
        let preview =
            serde_json::to_string(&preview).map_err(|_| Error::before(ErrorCode::Compile))?;
        if external.is_cancelled() || state.cancel.is_cancelled() {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        if Instant::now() >= deadline {
            return Err(Error::before(ErrorCode::ExpiredPreview));
        }
        Ok(Preparation::Prepared(Box::new(Prepared {
            compiled: *compiled,
            body,
            inner: self.inner.clone(),
            epoch: state.epoch,
            consent_revision,
            classes,
            cancel: state.cancel.clone(),
            external,
            preview_id: uuid::Uuid::new_v4().to_string(),
            created: now,
            deadline,
            input_token_bound,
            model,
            shape,
            image: Some(ImagePart {
                metadata: image,
                tokens: image_tokens,
                preview,
            }),
        })))
    }
    /// One real, tiny request (fixed prompt, 16 output tokens) with the stored key and this
    /// route's model, for the Settings "Test connection" button. Only a click calls it. It
    /// sends no user text and needs no sharing consent; it still bills the account for a few
    /// tokens. Provider failures are returned as a report (status and the provider's own
    /// text); only local problems (no key, cancelled, Keychain denied) are errors.
    pub(crate) async fn probe_connection(&self) -> Result<ConnectionTest> {
        let protocol = &self.inner.protocol;
        let (epoch, cancel, model, body) = {
            let state = lock(&self.inner.state)?;
            state.require_credential()?;
            (
                state.epoch,
                state.cancel.clone(),
                protocol.model(&state.route).to_owned(),
                protocol.test_body(&state.route),
            )
        };
        let key = self.key(epoch).await?;
        let started = Instant::now();
        let outcome = self
            .inner
            .http
            .probe(protocol, body, &key, &cancel, Duration::from_secs(20))
            .await?;
        let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(protocol.evaluate(
            &model,
            key.0.as_str(),
            outcome
                .as_ref()
                .map(|(status, body)| (*status, body.as_slice()))
                .map_err(|failure| *failure),
            latency_ms,
        ))
    }
    /// Only call after the user approved this exact preview ID. Consumes preparation once.
    pub async fn dispatch(
        &self,
        prepared: Prepared<P>,
        approved_preview_id: &str,
    ) -> Result<Response<P>> {
        self.dispatch_guarded(prepared, approved_preview_id, || true)
            .await
    }
    /// Native authority recheck after all asynchronous preflight, immediately
    /// before private request submission. No callback is retained by transport.
    pub async fn dispatch_guarded(
        &self,
        prepared: Prepared<P>,
        approved_preview_id: &str,
        before_send: impl FnOnce() -> bool,
    ) -> Result<Response<P>> {
        if !Arc::ptr_eq(&self.inner, &prepared.inner) || prepared.preview_id != approved_preview_id
        {
            return Err(Error::before(ErrorCode::PreviewMismatch));
        }
        if prepared.created.elapsed() > PREVIEW_LIFETIME || Instant::now() >= prepared.deadline {
            return Err(Error::before(ErrorCode::ExpiredPreview));
        }
        let stale = |state: &State<P::State>| {
            state.epoch != prepared.epoch
                || prepared.cancel.is_cancelled()
                || prepared.external.is_cancelled()
        };
        let _attempt = {
            let mut state = lock(&self.inner.state)?;
            if stale(&state) {
                return Err(Error::before(ErrorCode::Cancelled));
            }
            state.require_credential()?;
            if state.consent.as_ref().map(|g| g.revision) != Some(prepared.consent_revision) {
                return Err(Error::before(ErrorCode::ConsentRevoked));
            }
            if state.in_flight {
                return Err(Error::before(ErrorCode::Busy));
            }
            state.in_flight = true;
            Attempt {
                inner: &self.inner,
                epoch: prepared.epoch,
            }
        };
        let key_wait = Duration::from_secs(30)
            .min(prepared.deadline.saturating_duration_since(Instant::now()));
        let key = tokio::select! {biased;
            _ = prepared.cancel.cancelled_or(&prepared.external) =>
                return Err(Error::before(ErrorCode::Cancelled)),
            result = tokio::time::timeout(key_wait, self.key(prepared.epoch)) =>
                result.map_err(|_| Error::before(ErrorCode::Timeout))??,
        };
        if stale(&*lock(&self.inner.state)?) {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        // The state guard is dropped above: `before_send` takes the host's authority lock.
        if !before_send() {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        let protocol = &self.inner.protocol;
        let bytes = self
            .inner
            .http
            .send(
                protocol,
                prepared.body,
                &key,
                &prepared.cancel,
                &prepared.external,
                prepared.deadline,
            )
            .await
            .inspect_err(|error| {
                if let Ok(mut state) = lock(&self.inner.state) {
                    P::request_failed(&mut state.route, &prepared.shape, error);
                }
            })?;
        let (result, input_tokens, output_tokens) = protocol.parse(&prepared.shape, &bytes)?;
        {
            let mut state = lock(&self.inner.state)?;
            if stale(&state) {
                return Err(Error::after(ErrorCode::Cancelled));
            }
            state.provider_response_observed = true;
        }
        Ok(Response {
            compiled: prepared.compiled,
            result,
            inner: self.inner.clone(),
            epoch: prepared.epoch,
            cancel: prepared.cancel,
            external: prepared.external,
            input_tokens,
            output_tokens,
            deadline: prepared.deadline,
        })
    }
}
