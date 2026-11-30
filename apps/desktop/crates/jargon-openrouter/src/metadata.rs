use crate::{before, ErrorCode, Result};
use std::{future::Future, time::Duration};
/// Which public route check a request needs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// The pinned model and provider take the text request.
    Text,
    /// The same, and the model takes image input.
    Image,
}
#[derive(Clone)]
pub(crate) struct Metadata {
    client: reqwest::Client,
    url: String,
}
impl Metadata {
    /// `client` is the route's own inference client (HTTPS only, no proxy, no redirects), so
    /// the public check and the rewrite share one pooled connection to OpenRouter.
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            url: format!(
                "{}{}",
                jargon_direct_api::OPENROUTER_ORIGIN,
                jargon_direct_api::OPENROUTER_METADATA_PATH
            ),
        }
    }
    #[cfg(test)]
    pub fn local(url: String) -> Self {
        Self {
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .build()
                .unwrap(),
            url,
        }
    }
    /// Fetches and verifies the public route metadata for `check`.
    /// Nothing is sent once `cancelled` has resolved.
    pub async fn check(&self, check: Check, cancelled: impl Future<Output = ()>) -> Result<()> {
        let work = async {
            let mut response = self
                .client
                .get(&self.url)
                .header(reqwest::header::ACCEPT, "application/json")
                .header(reqwest::header::ACCEPT_ENCODING, "identity")
                .send()
                .await
                .map_err(|_| before(ErrorCode::ConnectionLost))?;
            if response.status().is_redirection() {
                return Err(before(ErrorCode::RedirectRejected));
            }
            if response.status().as_u16() == 404 {
                return Err(before(ErrorCode::UnavailableModel));
            }
            if response.status().as_u16() == 429 {
                return Err(before(ErrorCode::RateLimited));
            }
            if !response.status().is_success() {
                return Err(before(ErrorCode::ProviderUnavailable));
            }
            if response
                .headers()
                .get(reqwest::header::CONTENT_ENCODING)
                .is_some_and(|v| v.as_bytes() != b"identity")
            {
                return Err(before(ErrorCode::MalformedResponse));
            }
            if response.content_length().is_some_and(|n| n > 128 * 1024) {
                return Err(before(ErrorCode::ResponseTooLarge));
            }
            let mut body = vec![];
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| before(ErrorCode::ConnectionLost))?
            {
                if body.len() + chunk.len() > 128 * 1024 {
                    return Err(before(ErrorCode::ResponseTooLarge));
                }
                body.extend_from_slice(&chunk);
            }
            match check {
                Check::Text => jargon_direct_api::verify_openrouter_metadata(&body),
                Check::Image => jargon_direct_api::verify_openrouter_image_metadata(&body),
            }
        };
        tokio::select! {biased;
            _ = cancelled => Err(before(ErrorCode::Cancelled)),
            result = tokio::time::timeout(Duration::from_secs(5), work) =>
                result.map_err(|_| before(ErrorCode::Timeout))?,
        }
    }
}
