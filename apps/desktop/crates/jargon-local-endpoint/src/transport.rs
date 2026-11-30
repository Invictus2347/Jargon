use crate::{CancellationToken, EndpointError, EndpointResult};
use reqwest::{header, Client, Method, Url};
use serde_json::Value;
use std::{future::Future, net::IpAddr, time::Duration};
use tokio::time::Instant;

pub(crate) fn approved_origin(raw: &str) -> EndpointResult<String> {
    let mut url = Url::parse(raw).map_err(|_| EndpointError::InvalidOrigin)?;
    if raw.len() > 256
        || url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
        || url.port() == Some(0)
    {
        return Err(EndpointError::InvalidOrigin);
    }
    if url.host_str() == Some("localhost") {
        url.set_host(Some("127.0.0.1"))
            .map_err(|_| EndpointError::InvalidOrigin)?;
    }
    let host = url
        .host_str()
        .ok_or(EndpointError::InvalidOrigin)?
        .trim_matches(['[', ']']);
    let address: IpAddr = host.parse().map_err(|_| EndpointError::InvalidOrigin)?;
    if !address.is_loopback() {
        return Err(EndpointError::InvalidOrigin);
    }
    Ok(url.origin().ascii_serialization())
}
#[derive(Clone)]
pub(crate) struct Guard {
    pub external: CancellationToken,
    pub connection: CancellationToken,
    pub deadline: Instant,
}
impl Guard {
    pub fn check(&self) -> EndpointResult<()> {
        if self.external.is_cancelled() || self.connection.is_cancelled() {
            Err(EndpointError::Cancelled)
        } else if Instant::now() >= self.deadline {
            Err(EndpointError::Timeout)
        } else {
            Ok(())
        }
    }
    pub async fn run<T>(
        &self,
        future: impl Future<Output = EndpointResult<T>>,
    ) -> EndpointResult<T> {
        self.check()?;
        tokio::select! { biased;
            _ = self.external.cancelled() => Err(EndpointError::Cancelled),
            _ = self.connection.cancelled() => Err(EndpointError::Cancelled),
            output = tokio::time::timeout_at(self.deadline, future) => output.map_err(|_|EndpointError::Timeout)?,
        }
    }
}
#[derive(Clone)]
pub(crate) struct Http {
    client: Client,
    #[cfg(unix)]
    socket: Option<SocketBinding>,
}
impl Http {
    pub fn new() -> EndpointResult<Self> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .http1_only()
            .pool_max_idle_per_host(0)
            .connect_timeout(Duration::from_secs(3))
            .user_agent("Jargon-local-endpoint/1")
            .build()
            .map_err(|_| EndpointError::Internal)?;
        Ok(Self {
            client,
            #[cfg(unix)]
            socket: None,
        })
    }
    #[cfg(unix)]
    pub fn for_private_unix_socket(path: &std::path::Path) -> EndpointResult<Self> {
        let binding = SocketBinding::read(path)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .http1_only()
            .pool_max_idle_per_host(0)
            .connect_timeout(Duration::from_secs(3))
            .unix_socket(path)
            .build()
            .map_err(|_| EndpointError::Internal)?;
        Ok(Self {
            client,
            socket: Some(binding),
        })
    }
    /// Sends one request and returns the response once its status and encoding are
    /// acceptable. No redirect is followed and the body has not been read yet.
    async fn send(
        &self,
        origin: &str,
        path: &str,
        body: Option<&Value>,
        guard: &Guard,
    ) -> EndpointResult<reqwest::Response> {
        #[cfg(unix)]
        if let Some(binding) = &self.socket {
            if origin != "http://127.0.0.1" || &SocketBinding::read(&binding.path)? != binding {
                return Err(EndpointError::ConnectionLost);
            }
        }
        // Both origin and fixed route are owned by this adapter; no response link is followed.
        let url = format!("{origin}{path}");
        let mut request = self
            .client
            .request(
                if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                url,
            )
            .header(header::ACCEPT, "application/json, text/event-stream")
            .header(header::ACCEPT_ENCODING, "identity");
        if let Some(body) = body {
            let bytes = serde_json::to_vec(body).map_err(|_| EndpointError::InvalidInput)?;
            if bytes.len() > 256 * 1024 {
                return Err(EndpointError::RequestTooLarge);
            }
            request = request
                .header(header::CONTENT_TYPE, "application/json")
                .body(bytes);
        }
        let response = guard
            .run(async { request.send().await.map_err(network_error) })
            .await?;
        if response.status().is_redirection() {
            return Err(EndpointError::RedirectRejected);
        }
        if !response.status().is_success() {
            return Err(match response.status().as_u16() {
                404 | 405 => EndpointError::UnsupportedProtocol,
                503 => EndpointError::ServerUnavailable,
                status => EndpointError::HttpStatus(status),
            });
        }
        if response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|v| v.as_bytes() != b"identity")
        {
            return Err(EndpointError::UnsupportedEncoding);
        }
        Ok(response)
    }
    pub async fn json(
        &self,
        origin: &str,
        path: &str,
        body: Option<&Value>,
        limit: usize,
        guard: &Guard,
    ) -> EndpointResult<Value> {
        let response = self.send(origin, path, body, guard).await?;
        if media_type(&response).as_deref() != Some("application/json") {
            return Err(EndpointError::UnsupportedProtocol);
        }
        read_json(response, limit, guard).await
    }
    /// A chat completion requested with `stream: true`. A server that streams is
    /// read as server-sent events, with `idle` as the longest silence tolerated
    /// once the reply has begun; one that ignores `stream` answers plain JSON, which is
    /// read as before. Either way the caller gets one completion-shaped value, so
    /// the same strict validation runs on it. Nothing is surfaced mid-stream.
    pub async fn chat_completion(
        &self,
        origin: &str,
        body: &Value,
        limit: usize,
        idle: Duration,
        guard: &Guard,
    ) -> EndpointResult<Value> {
        let response = self
            .send(origin, "/v1/chat/completions", Some(body), guard)
            .await?;
        match media_type(&response).as_deref() {
            Some("application/json") => read_json(response, limit, guard).await,
            Some("text/event-stream") => read_events(response, limit, idle, guard).await,
            _ => Err(EndpointError::UnsupportedProtocol),
        }
    }
}
fn media_type(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(|v| v.trim().to_ascii_lowercase())
}
async fn read_json(
    mut response: reqwest::Response,
    limit: usize,
    guard: &Guard,
) -> EndpointResult<Value> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(EndpointError::ResponseTooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = guard
        .run(async { response.chunk().await.map_err(network_error) })
        .await?
    {
        if bytes
            .len()
            .checked_add(chunk.len())
            .is_none_or(|n| n > limit)
        {
            return Err(EndpointError::ResponseTooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    guard.check()?;
    serde_json::from_slice(&bytes).map_err(|_| EndpointError::MalformedResponse)
}
/// Folds OpenAI-style `data:` events into the single completion they describe:
/// the concatenated `delta.content`, the one choice's finish reason, and the
/// usage block if the server sent one. `reasoning` deltas are not content.
async fn read_events(
    mut response: reqwest::Response,
    limit: usize,
    idle: Duration,
    guard: &Guard,
) -> EndpointResult<Value> {
    let mut pending: Vec<u8> = Vec::new();
    let mut total = 0usize;
    let mut stream = ChatStream::default();
    'read: loop {
        // Before the first content a model is still reading the prompt, which on
        // a model that has only just loaded can outlast `idle`; the request
        // deadline bounds that wait. Once it is writing, a silence means a stall.
        let reading_prompt = stream.content.is_empty();
        let chunk = guard
            .run(async {
                if reading_prompt {
                    return response.chunk().await.map_err(network_error);
                }
                tokio::time::timeout(idle, response.chunk())
                    .await
                    .map_err(|_| EndpointError::Timeout)?
                    .map_err(network_error)
            })
            .await?;
        let Some(chunk) = chunk else { break };
        total = total.saturating_add(chunk.len());
        if total > limit {
            return Err(EndpointError::ResponseTooLarge);
        }
        pending.extend_from_slice(&chunk);
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            if stream.line(&line)? {
                break 'read;
            }
        }
    }
    if !pending.is_empty() {
        stream.line(&pending)?;
    }
    guard.check()?;
    stream.finish()
}
#[derive(Default)]
struct ChatStream {
    content: String,
    finish: Option<String>,
    usage: Option<Value>,
    seen_choice: bool,
}
impl ChatStream {
    /// True once the stream has said it is done.
    fn line(&mut self, raw: &[u8]) -> EndpointResult<bool> {
        let line = std::str::from_utf8(raw).map_err(|_| EndpointError::MalformedResponse)?;
        let line = line.trim_end_matches(['\r', '\n']);
        // Comments (": keep-alive") and other fields carry no data.
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(false);
        };
        let data = data.trim();
        if data == "[DONE]" {
            return Ok(true);
        }
        if data.is_empty() {
            return Ok(false);
        }
        let event: Value =
            serde_json::from_str(data).map_err(|_| EndpointError::MalformedResponse)?;
        if event.get("error").is_some() {
            return Err(EndpointError::MalformedResponse);
        }
        if let Some(usage) = event.get("usage").filter(|u| u.is_object()) {
            self.usage = Some(usage.clone());
        }
        let Some(choices) = event.get("choices").and_then(Value::as_array) else {
            return Ok(false);
        };
        // A usage-only event has an empty list; more than one choice is unsupported.
        if choices.len() > 1 {
            return Err(EndpointError::MalformedResponse);
        }
        if let Some(choice) = choices.first() {
            self.seen_choice = true;
            if let Some(piece) = choice.pointer("/delta/content").and_then(Value::as_str) {
                if self.content.len() + piece.len() > crate::openai::MAX_STREAM_CONTENT {
                    return Err(EndpointError::ResponseTooLarge);
                }
                self.content.push_str(piece);
            }
            if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                self.finish = Some(reason.to_owned());
            }
        }
        Ok(false)
    }
    fn finish(self) -> EndpointResult<Value> {
        // A stream that ended without a finish reason was cut off.
        if !self.seen_choice {
            return Err(EndpointError::MalformedResponse);
        }
        let finish = self.finish.ok_or(EndpointError::ConnectionLost)?;
        let mut completion = serde_json::json!({
            "choices": [{
                "index": 0,
                "finish_reason": finish,
                "message": {"role": "assistant", "content": self.content},
            }],
        });
        if let Some(usage) = self.usage {
            completion["usage"] = usage;
        }
        Ok(completion)
    }
}
fn network_error(error: reqwest::Error) -> EndpointError {
    if error.is_timeout() {
        EndpointError::Timeout
    } else if error.is_connect() {
        EndpointError::ServerUnavailable
    } else {
        EndpointError::ConnectionLost
    }
}

#[cfg(unix)]
#[derive(Clone, PartialEq, Eq)]
struct SocketBinding {
    path: std::path::PathBuf,
    parent_device: u64,
    parent_inode: u64,
    socket_device: u64,
    socket_inode: u64,
}
#[cfg(unix)]
impl SocketBinding {
    fn read(path: &std::path::Path) -> EndpointResult<Self> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let parent = path.parent().ok_or(EndpointError::InvalidOrigin)?;
        let p = std::fs::symlink_metadata(parent).map_err(|_| EndpointError::ConnectionLost)?;
        let s = std::fs::symlink_metadata(path).map_err(|_| EndpointError::ConnectionLost)?;
        if !path.is_absolute()
            || std::fs::canonicalize(parent).map_err(|_| EndpointError::InvalidOrigin)? != parent
            || !p.is_dir()
            || p.mode() & 0o777 != 0o700
            || !s.file_type().is_socket()
            || p.uid() != s.uid()
            // SAFETY: geteuid takes no arguments, cannot fail and touches no memory.
            || p.uid() != unsafe { libc::geteuid() }
        {
            return Err(EndpointError::InvalidOrigin);
        }
        Ok(Self {
            path: path.into(),
            parent_device: p.dev(),
            parent_inode: p.ino(),
            socket_device: s.dev(),
            socket_inode: s.ino(),
        })
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;
    use std::os::unix::{fs::PermissionsExt, net::UnixListener};
    #[tokio::test]
    async fn private_socket_rejects_replacement_alias_and_public_directory() {
        let path = std::path::PathBuf::from(format!(
            "/private/tmp/jargon-uds-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = path.join("model.sock");
        let first = UnixListener::bind(&socket).unwrap();
        let http = Http::for_private_unix_socket(&socket).unwrap();
        let alias = path.join("alias.sock");
        std::os::unix::fs::symlink(&socket, &alias).unwrap();
        assert!(Http::for_private_unix_socket(&alias).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Http::for_private_unix_socket(&socket).is_err());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_file(&socket).unwrap();
        let second = UnixListener::bind(&socket).unwrap();
        let guard = Guard {
            external: CancellationToken::new(),
            connection: CancellationToken::new(),
            deadline: Instant::now() + Duration::from_secs(1),
        };
        assert_eq!(
            http.json("http://127.0.0.1", "/health", None, 1024, &guard)
                .await,
            Err(EndpointError::ConnectionLost)
        );
        assert_eq!(
            http.json("http://127.0.0.1:9999", "/health", None, 1024, &guard)
                .await,
            Err(EndpointError::ConnectionLost)
        );
        drop((first, second));
        std::fs::remove_dir_all(path).unwrap();
    }
}
