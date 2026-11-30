//! OpenRouter route verification around the shared native credential/consent/review lifecycle.
mod metadata;
pub mod pkce;
use jargon_compose::{ComposeRequestV1, Connection, Identity, PolicyStamp};
pub use jargon_direct_api::{
    ApiKey, ConnectionTest, ConsentGrant, DataClass, Error, ErrorCode, OpenRouterProfile,
    PayloadPreview, Profile, Result, RouteDisclosure, LEGACY_OPENROUTER_MODELS, OPENROUTER_MODEL,
    OPENROUTER_ORIGIN,
};
use jargon_direct_api::{
    CredentialOperation, OpenAi, Preparation, Prepared, Response, Service, Snapshot,
};
use jargon_sync::CancellationToken;
use metadata::Check;
use serde::Serialize;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
/// How long a passed route check is trusted, so one rewrite's prepare and send share one
/// fetch; an explicit Check always fetches.
const VERIFIED_FOR: Duration = Duration::from_secs(60);
/// When the route last passed each check. An image pass is also a text pass.
#[derive(Default)]
struct Verified {
    text: Option<Instant>,
    image: Option<Instant>,
}
fn before(code: ErrorCode) -> Error {
    Error {
        code,
        request_may_have_been_received: false,
        usage_may_have_been_charged: false,
    }
}
fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    jargon_sync::lock(mutex, before(ErrorCode::State))
}
/// What a route check stops for, besides a change of the route itself.
enum Until<'a> {
    Request(&'a Prepared<OpenAi>),
    Token(&'a CancellationToken),
}
impl Until<'_> {
    fn reached(&self) -> bool {
        match self {
            Self::Request(prepared) => prepared.is_cancelled(),
            Self::Token(token) => token.is_cancelled(),
        }
    }
    async fn wait(&self) {
        match self {
            Self::Request(prepared) => prepared.cancelled().await,
            Self::Token(token) => token.cancelled().await,
        }
    }
}
#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MetadataStatus {
    pub checked_at_unix_ms: Option<u64>,
    pub available: Option<bool>,
    pub image_available: Option<bool>,
    pub error: Option<ErrorCode>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRouterSnapshot {
    pub connection: Snapshot<Option<RouteDisclosure>>,
    pub route_metadata: MetadataStatus,
}
#[derive(Clone)]
pub struct OpenRouterService {
    inner: Service<OpenAi>,
    metadata: metadata::Metadata,
    status: Arc<Mutex<MetadataStatus>>,
    verified: Arc<Mutex<Verified>>,
    /// Cancelled and replaced by every credential or consent change, which ends a check in flight.
    route: Arc<Mutex<CancellationToken>>,
}
pub struct PreparedOpenRouter {
    inner: Prepared<OpenAi>,
}
impl PreparedOpenRouter {
    pub fn preview(&self) -> PayloadPreview {
        self.inner.preview()
    }
}
pub enum OpenRouterPreparation {
    Bypass { text: String, reason: &'static str },
    Prepared(Box<PreparedOpenRouter>),
}
impl OpenRouterService {
    pub fn new(profile: Profile, route: OpenRouterProfile) -> Result<Self> {
        route.validate()?;
        Ok(Self::around(Service::<OpenAi>::for_openrouter(
            profile, route,
        )?))
    }
    fn around(inner: Service<OpenAi>) -> Self {
        Self {
            metadata: metadata::Metadata::new(inner.http_client()),
            inner,
            status: Arc::new(Mutex::new(MetadataStatus::default())),
            verified: Arc::new(Mutex::new(Verified::default())),
            route: Arc::new(Mutex::new(CancellationToken::new())),
        }
    }
    /// Ends any route check in flight. Never fails: revoking, cancelling and disconnecting
    /// must always reach the purge that follows. A poisoned lock still has its token
    /// cancelled, which only stops work; the token is not replaced, so every later check
    /// reads the lock and fails closed.
    fn invalidate(&self) {
        match self.route.lock() {
            Ok(mut route) => {
                route.cancel();
                *route = CancellationToken::new();
            }
            Err(poisoned) => poisoned.get_ref().cancel(),
        }
    }
    pub fn prepare_set_key(&self, key: ApiKey) -> Result<CredentialOperation<OpenAi>> {
        self.invalidate();
        self.inner.prepare_set_key(key)
    }
    pub fn prepare_restore_key(&self) -> Result<CredentialOperation<OpenAi>> {
        self.invalidate();
        self.inner.prepare_restore_key()
    }
    pub fn prepare_disconnect(&self) -> Result<CredentialOperation<OpenAi>> {
        self.invalidate();
        self.inner.prepare_disconnect()
    }
    pub fn set_key(&self, key: ApiKey) -> Result<()> {
        self.invalidate();
        self.inner.set_key(key)
    }
    pub fn restore_key(&self) -> Result<()> {
        self.invalidate();
        self.inner.restore_key()
    }
    pub fn disconnect(&self) -> Result<()> {
        self.invalidate();
        self.inner.disconnect()
    }
    /// Launch-time restore of a saved key by presence alone (no Keychain access prompt).
    pub fn sync_credential_presence(&self) -> Result<bool> {
        self.inner.sync_credential_presence()
    }
    pub fn cancel_current(&self) -> Result<()> {
        self.invalidate();
        self.inner.cancel_current()
    }
    /// Ends consent and drops the key held in memory (a privacy purge).
    pub fn revoke_consent(&self) -> Result<()> {
        self.invalidate();
        self.inner.revoke_consent()
    }
    /// Whether both handles are the same connection, not merely the same profile.
    pub fn same_instance(&self, other: &Self) -> bool {
        self.inner.same_instance(&other.inner)
    }
    pub fn grant_consent(&self, grant: ConsentGrant) -> Result<()> {
        self.invalidate();
        self.inner.grant_consent(grant)
    }
    pub fn connection(&self) -> Result<Connection> {
        self.inner.connection()
    }
    /// Key-down warm-up of the route's pooled connection; see `Service::<OpenAi>::prewarm`.
    pub async fn prewarm(&self) {
        self.inner.prewarm().await
    }
    /// One tiny real request with the stored key and the pinned OpenAI-only route.
    pub async fn test_connection(&self) -> Result<ConnectionTest> {
        self.inner.test_connection().await
    }
    pub fn snapshot(&self) -> Result<OpenRouterSnapshot> {
        Ok(OpenRouterSnapshot {
            connection: self.inner.snapshot()?,
            route_metadata: lock(&self.status)?.clone(),
        })
    }
    /// Passes without fetching when the same check passed within `VERIFIED_FOR`.
    async fn verify_recent(&self, until: Until<'_>, check: Check) -> Result<()> {
        {
            let verified = lock(&self.verified)?;
            let at = match check {
                Check::Image => verified.image,
                Check::Text => verified.text.max(verified.image),
            };
            if at.is_some_and(|at| at.elapsed() < VERIFIED_FOR) {
                return if until.reached() {
                    Err(before(ErrorCode::Cancelled))
                } else {
                    Ok(())
                };
            }
        }
        self.verify_kind(until, check).await
    }
    async fn verify_kind(&self, until: Until<'_>, check: Check) -> Result<()> {
        let route = lock(&self.route)?.clone();
        let stopped = async {
            tokio::select! {
                _ = route.cancelled() => {}
                _ = until.wait() => {}
            }
        };
        let result = self.metadata.check(check, stopped).await;
        if route.is_cancelled() || until.reached() {
            return Err(before(ErrorCode::Cancelled));
        }
        let checked_at_unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok());
        {
            let mut verified = lock(&self.verified)?;
            let now = result.is_ok().then(Instant::now);
            if check == Check::Image {
                verified.image = now;
                if !matches!(result, Err(ref error) if error.code == ErrorCode::UnsupportedModality)
                {
                    verified.text = now;
                }
            } else {
                verified.text = now;
                verified.image = verified.image.filter(|_| now.is_some());
            }
        }
        let mut status = lock(&self.status)?;
        status.checked_at_unix_ms = checked_at_unix_ms;
        if check == Check::Image {
            status.image_available = Some(result.is_ok());
            status.available = Some(
                result.is_ok()
                    || matches!(result, Err(ref error) if error.code == ErrorCode::UnsupportedModality),
            );
            status.error = if status.available == Some(false) {
                result.as_ref().err().map(|error| error.code.clone())
            } else {
                None
            };
        } else {
            status.available = Some(result.is_ok());
            status.image_available = None;
            status.error = result.as_ref().err().map(|error| error.code.clone());
        }
        result
    }
    /// Public metadata check only: no credential, private payload, inference or billing.
    pub async fn check_route(&self, cancel: CancellationToken) -> Result<MetadataStatus> {
        self.verify_kind(Until::Token(&cancel), Check::Text).await?;
        Ok(self.snapshot()?.route_metadata)
    }
    /// Public metadata only. Host must run before capture; rechecked before Send.
    pub async fn check_image_route(&self, cancel: CancellationToken) -> Result<MetadataStatus> {
        self.verify_kind(Until::Token(&cancel), Check::Image)
            .await?;
        Ok(self.snapshot()?.route_metadata)
    }
    #[allow(clippy::too_many_arguments)]
    pub async fn prepare_image(
        &self,
        request: jargon_compose::ComposeRequestV2,
        png: zeroize::Zeroizing<Vec<u8>>,
        identity: &Identity,
        policy: &PolicyStamp,
        cancel: CancellationToken,
        deadline: std::time::Instant,
    ) -> Result<OpenRouterPreparation> {
        // Bind native consent/authority before asynchronous metadata work. A
        // cancellation/profile change cannot acquire a successor lease on return.
        let Preparation::Prepared(prepared) = self
            .inner
            .prepare_image(request, png, identity, policy, cancel, deadline)?
        else {
            return Err(before(ErrorCode::UnsupportedModality));
        };
        self.verify_recent(Until::Request(&prepared), Check::Image)
            .await?;
        Ok(OpenRouterPreparation::Prepared(Box::new(
            PreparedOpenRouter { inner: *prepared },
        )))
    }
    pub async fn prepare(
        &self,
        request: ComposeRequestV1,
        identity: &Identity,
        policy: &PolicyStamp,
        cancel: CancellationToken,
    ) -> Result<OpenRouterPreparation> {
        match self.inner.prepare(request, identity, policy, cancel)? {
            Preparation::Bypass { text, reason } => {
                Ok(OpenRouterPreparation::Bypass { text, reason })
            }
            Preparation::Prepared(prepared) => {
                self.verify_recent(Until::Request(&prepared), Check::Text)
                    .await?;
                Ok(OpenRouterPreparation::Prepared(Box::new(
                    PreparedOpenRouter { inner: *prepared },
                )))
            }
        }
    }
    pub async fn dispatch(
        &self,
        prepared: PreparedOpenRouter,
        approved_preview_id: &str,
    ) -> Result<Response<OpenAi>> {
        self.dispatch_guarded(prepared, approved_preview_id, || true)
            .await
    }
    pub async fn dispatch_guarded(
        &self,
        prepared: PreparedOpenRouter,
        approved_preview_id: &str,
        before_send: impl FnOnce() -> bool,
    ) -> Result<Response<OpenAi>> {
        let check = if prepared.inner.is_image() {
            Check::Image
        } else {
            Check::Text
        };
        self.verify_recent(Until::Request(&prepared.inner), check)
            .await?;
        self.inner
            .dispatch_guarded(prepared.inner, approved_preview_id, before_send)
            .await
    }
}
#[cfg(test)]
mod tests;
