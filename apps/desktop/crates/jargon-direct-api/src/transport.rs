use crate::connection_test::NetFailure;
use crate::service::Protocol;
use crate::{ApiKey, Error, ErrorCode, Result};
use jargon_sync::CancellationToken;
use reqwest::{header, Client};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};
struct WireOwner {
    body: Zeroizing<Vec<u8>>,
    #[cfg(test)]
    drop_probe: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}
impl WireOwner {
    fn new(body: Zeroizing<Vec<u8>>) -> Self {
        Self {
            body,
            #[cfg(test)]
            drop_probe: None,
        }
    }
}
impl AsRef<[u8]> for WireOwner {
    fn as_ref(&self) -> &[u8] {
        &self.body
    }
}
impl Drop for WireOwner {
    fn drop(&mut self) {
        self.body.zeroize();
        #[cfg(test)]
        if let Some(probe) = &self.drop_probe {
            probe.store(true, std::sync::atomic::Ordering::Release);
        }
    }
}

pub(crate) struct Http {
    client: Client,
    url: String,
    timeout: Duration,
    /// When the pooled connection to this origin last carried traffic (a prewarm or a real call).
    warmed: Mutex<Option<Instant>>,
}
/// A connection that carried traffic this recently is assumed still open. Idle pooled
/// connections are dropped by `POOL_IDLE` well before a provider closes its own side.
const WARM_FOR: Duration = Duration::from_secs(20);
const POOL_IDLE: Duration = Duration::from_secs(45);
/// The longest reply read; a rewrite result is far smaller.
const MAX_RESPONSE: usize = 128 * 1024;
impl Http {
    pub(crate) fn new(url: String, timeout: Duration) -> Result<Self> {
        Self::build(url, timeout, true)
    }
    /// The loopback servers tests stand up speak plain HTTP.
    #[cfg(test)]
    pub(crate) fn local(url: String, timeout: Duration) -> Result<Self> {
        Self::build(url, timeout, false)
    }
    fn build(url: String, timeout: Duration, https_only: bool) -> Result<Self> {
        let client = Client::builder()
            .https_only(https_only)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(5))
            // One long-lived client per provider keeps its TLS session and keep-alive
            // connection between dictations; never reuse one the provider may have closed.
            .pool_idle_timeout(POOL_IDLE)
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .map_err(|_| Error::before(ErrorCode::State))?;
        Ok(Self {
            client,
            url,
            timeout,
            warmed: Mutex::new(None),
        })
    }
    pub(crate) fn url(&self) -> &str {
        &self.url
    }
    pub(crate) fn timeout(&self) -> Duration {
        self.timeout
    }
    pub(crate) fn client(&self) -> &Client {
        &self.client
    }
    fn touch(&self) {
        if let Ok(mut warmed) = self.warmed.lock() {
            *warmed = Some(Instant::now());
        }
    }
    /// Opens (or refreshes) the pooled connection to the provider origin while the user is
    /// still speaking, so the real request skips DNS, TCP and TLS. It is a bodyless HEAD to
    /// the origin root: no credentials, no user data, and the answer is discarded. A failure
    /// only means the real request connects for itself. Skipped when traffic is recent.
    pub(crate) async fn prewarm(&self) {
        if self
            .warmed
            .lock()
            .ok()
            .and_then(|w| *w)
            .is_some_and(|at| at.elapsed() < WARM_FOR)
        {
            return;
        }
        let Ok(url) = reqwest::Url::parse(&self.url) else {
            return;
        };
        let origin = url.origin().ascii_serialization();
        let started = Instant::now();
        let sent = self
            .client
            .head(origin)
            .timeout(Duration::from_secs(4))
            .send()
            .await;
        if sent.is_ok() {
            self.touch();
        }
        jargon_latency::record(jargon_latency::Span::NetPrewarm, started);
    }
    /// One request whose every HTTP outcome is returned as (status, body), not
    /// mapped to an error: the connection test shows the provider's own answer.
    /// The body is bounded; redirects are refused like everywhere else.
    pub(crate) async fn probe<P: Protocol>(
        &self,
        protocol: &P,
        body: Vec<u8>,
        key: &ApiKey,
        cancel: &CancellationToken,
        timeout: Duration,
    ) -> Result<std::result::Result<(u16, Vec<u8>), NetFailure>> {
        let request = self.post(protocol, key)?.body(body);
        let work = async {
            let mut response = match request.send().await {
                Ok(response) => response,
                Err(e) if e.is_timeout() => return Err(NetFailure::Timeout),
                Err(_) => return Err(NetFailure::Unreachable),
            };
            let status = response.status().as_u16();
            if response.status().is_redirection() {
                return Err(NetFailure::Redirected);
            }
            let mut bytes = Vec::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        // Past the bound the status is still the answer; keep the head.
                        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE {
                            break;
                        }
                        bytes.extend_from_slice(&chunk);
                    }
                    Ok(None) => break,
                    Err(_) => return Err(NetFailure::Unreachable),
                }
            }
            Ok((status, bytes))
        };
        tokio::select! {biased;
            _ = cancel.cancelled() => Err(Error::before(ErrorCode::Cancelled)),
            result = tokio::time::timeout(timeout.min(self.timeout), work) =>
                Ok(result.unwrap_or(Err(NetFailure::Timeout))),
        }
    }
    /// A JSON POST to the route URL with the protocol's authentication.
    fn post<P: Protocol>(&self, protocol: &P, key: &ApiKey) -> Result<reqwest::RequestBuilder> {
        Ok(protocol
            .authorize(self.client.post(&self.url), key)?
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json")
            .header(header::ACCEPT_ENCODING, "identity"))
    }
    pub(crate) async fn send<P: Protocol>(
        &self,
        protocol: &P,
        body: Zeroizing<Vec<u8>>,
        key: &ApiKey,
        cancel: &CancellationToken,
        external: &CancellationToken,
        deadline: Instant,
    ) -> Result<Vec<u8>> {
        if cancel.is_cancelled() || external.is_cancelled() {
            return Err(Error::before(ErrorCode::Cancelled));
        }
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| Error::before(ErrorCode::ExpiredPreview))?;
        let timeout = self.timeout.min(Duration::from_secs(60)).min(remaining);
        let request = self
            .post(protocol, key)?
            .body(bytes::Bytes::from_owner(WireOwner::new(body)));
        // Once send is polled, remote receipt/usage is uncertain even after local cancellation.
        let work = async {
            let sent = Instant::now();
            let mut response = request.send().await.map_err(|e| {
                Error::after(if e.is_timeout() {
                    ErrorCode::Timeout
                } else {
                    ErrorCode::ConnectionLost
                })
            })?;
            jargon_latency::record(jargon_latency::Span::NetTtfb, sent);
            self.touch();
            let headers_at = Instant::now();
            let status = response.status().as_u16();
            if response.status().is_redirection() {
                return Err(Error::after(ErrorCode::RedirectRejected));
            }
            if response
                .headers()
                .get(header::CONTENT_ENCODING)
                .is_some_and(|v| v.as_bytes() != b"identity")
            {
                return Err(Error::after(ErrorCode::MalformedResponse));
            }
            if response
                .content_length()
                .is_some_and(|n| n > MAX_RESPONSE as u64)
            {
                return Err(Error::after(ErrorCode::ResponseTooLarge));
            }
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| Error::after(ErrorCode::ConnectionLost))?
            {
                if body.len().saturating_add(chunk.len()) > MAX_RESPONSE {
                    return Err(Error::after(ErrorCode::ResponseTooLarge));
                }
                body.extend_from_slice(&chunk);
            }
            jargon_latency::record(jargon_latency::Span::NetBody, headers_at);
            if !(200..300).contains(&status) {
                return Err(Error::after(protocol.failure_code(status, &body)));
            }
            Ok(body)
        };
        tokio::select! {biased;
            _ = cancel.cancelled_or(external) => Err(Error::after(ErrorCode::Cancelled)),
            result = tokio::time::timeout(timeout, work) => result.map_err(|_| Error::after(ErrorCode::Timeout))?,
        }
    }
}

/// A header value that never appears in debug output.
pub(crate) fn secret_header(value: &str) -> Result<header::HeaderValue> {
    let mut header = header::HeaderValue::from_str(value)
        .map_err(|_| Error::before(ErrorCode::InvalidCredential))?;
    header.set_sensitive(true);
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn http_bytes_keep_the_zeroizing_owner_without_copy_until_last_clone() {
        use std::sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        };
        let probe = Arc::new(AtomicBool::new(false));
        let body = Zeroizing::new(vec![7; 1024]);
        let pointer = body.as_ptr();
        let owner = WireOwner {
            body,
            drop_probe: Some(probe.clone()),
        };
        let bytes = bytes::Bytes::from_owner(owner);
        assert_eq!(bytes.as_ptr(), pointer);
        let cloned = bytes.clone();
        drop(bytes);
        assert!(!probe.load(Ordering::Acquire));
        drop(cloned);
        assert!(probe.load(Ordering::Acquire));
    }
}
