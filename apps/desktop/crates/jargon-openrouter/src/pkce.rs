//! Bounded native OpenRouter PKCE API-key provisioning. No renderer sees secrets.
use crate::ApiKey;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use zeroize::Zeroizing;
const AUTH: &str = "https://openrouter.ai/auth";
const EXCHANGE: &str = "https://openrouter.ai/api/v1/auth/keys";
const LIFETIME: Duration = Duration::from_secs(300);
const MAX_CALLBACK: usize = 8192;
const MAX_RESPONSE: usize = 16384;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PkceError {
    Random,
    Listener,
    InvalidCallback,
    Denied,
    Cancelled,
    Expired,
    Transport,
    Response,
    AccountMismatch,
}
#[derive(Clone)]
pub struct Cancellation(Arc<AtomicBool>);
impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub profile_id: String,
    pub generation: u32,
}
pub struct Attempt {
    listener: TcpListener,
    host: String,
    path: Zeroizing<String>,
    verifier: Zeroizing<String>,
    url: Zeroizing<String>,
    binding: Binding,
    cancel: Cancellation,
    expires: Instant,
}
pub struct ProvisionedKey {
    key: ApiKey,
    user_id: Option<String>,
    binding: Binding,
    cancel: Cancellation,
    expires: Instant,
}
impl ProvisionedKey {
    pub fn binding(&self) -> &Binding {
        &self.binding
    }
    pub fn user_id(&self) -> Option<&str> {
        self.user_id.as_deref()
    }
    /// Consume under the host lifecycle lock, immediately before preparing the
    /// existing credential-epoch operation. Null identity never proves a match.
    pub fn into_key(
        self,
        current: &Binding,
        expected_account: Option<&str>,
    ) -> Result<ApiKey, PkceError> {
        check(&self.cancel, self.expires)?;
        if &self.binding != current {
            return Err(PkceError::Cancelled);
        }
        if expected_account.is_some() && expected_account != self.user_id.as_deref() {
            return Err(PkceError::AccountMismatch);
        }
        Ok(self.key)
    }
}
fn check(cancel: &Cancellation, expires: Instant) -> Result<(), PkceError> {
    if cancel.cancelled() {
        Err(PkceError::Cancelled)
    } else if Instant::now() >= expires {
        Err(PkceError::Expired)
    } else {
        Ok(())
    }
}
fn encode(bytes: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut bits = 0u32;
    let mut count = 0;
    for b in bytes {
        bits = (bits << 8) | u32::from(*b);
        count += 8;
        while count >= 6 {
            count -= 6;
            out.push(ABC[((bits >> count) & 63) as usize] as char);
        }
    }
    if count > 0 {
        out.push(ABC[((bits << (6 - count)) & 63) as usize] as char);
    }
    out
}
fn random() -> Result<Zeroizing<String>, PkceError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| PkceError::Random)?;
    Ok(Zeroizing::new(encode(bytes.as_ref())))
}
fn challenge(verifier: &str) -> String {
    encode(&Sha256::digest(verifier.as_bytes()))
}
impl Attempt {
    pub async fn bind(profile_id: String, generation: u32) -> Result<Self, PkceError> {
        if profile_id.is_empty() || profile_id.len() > 128 {
            return Err(PkceError::InvalidCallback);
        }
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| PkceError::Listener)?;
        let host = format!(
            "localhost:{}",
            listener
                .local_addr()
                .map_err(|_| PkceError::Listener)?
                .port()
        );
        let verifier = random()?;
        let path = Zeroizing::new(format!("/callback/{}", *random()?));
        let mut url = reqwest::Url::parse(AUTH).map_err(|_| PkceError::Transport)?;
        url.query_pairs_mut()
            .append_pair("callback_url", &format!("http://{host}{}", *path))
            .append_pair("code_challenge", &challenge(&verifier))
            .append_pair("code_challenge_method", "S256")
            .append_pair("key_label", "Jargon");
        Ok(Self {
            listener,
            host,
            path,
            verifier,
            url: Zeroizing::new(url.to_string()),
            binding: Binding {
                profile_id,
                generation,
            },
            cancel: Cancellation(Arc::new(AtomicBool::new(false))),
            expires: Instant::now() + LIFETIME,
        })
    }
    /// Native browser opener only; never log or return this URL to renderer IPC.
    pub fn authorization_url(&self) -> &str {
        &self.url
    }
    pub fn cancellation_handle(&self) -> Cancellation {
        self.cancel.clone()
    }
    pub fn binding(&self) -> &Binding {
        &self.binding
    }
    pub async fn wait(self) -> Result<ProvisionedKey, PkceError> {
        let code = self.receive().await?;
        // Close the listener before any exchange: no second callback can queue.
        drop(self.listener);
        check(&self.cancel, self.expires)?;
        let (key, user_id) = exchange(&code, &self.verifier, &self.cancel, self.expires).await?;
        check(&self.cancel, self.expires)?;
        Ok(ProvisionedKey {
            key,
            user_id,
            binding: self.binding,
            cancel: self.cancel,
            expires: self.expires,
        })
    }
    async fn receive(&self) -> Result<Zeroizing<String>, PkceError> {
        loop {
            check(&self.cancel, self.expires)?;
            let accepted = tokio::select! {value=self.listener.accept()=>Some(value),_=tokio::time::sleep(Duration::from_millis(25))=>None};
            let Some(accepted) = accepted else {
                continue;
            };
            let (mut stream, peer) = accepted.map_err(|_| PkceError::Listener)?;
            if !peer.ip().is_loopback() {
                continue;
            }
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                read_callback(&mut stream, &self.host, &self.path),
            )
            .await;
            check(&self.cancel, self.expires)?;
            match result {
                Ok(Ok(code)) => {
                    reply(&mut stream, true).await;
                    return Ok(code);
                }
                Ok(Err(PkceError::Denied)) => {
                    reply(&mut stream, false).await;
                    return Err(PkceError::Denied);
                }
                _ => {
                    reply(&mut stream, false).await;
                }
            }
        }
    }
}
async fn reply(stream: &mut TcpStream, ok: bool) {
    let (status, body) = if ok {
        (
            "200 OK",
            "Return to Jargon to finish connecting your account.\n",
        )
    } else {
        ("400 Bad Request", "Authorization not accepted")
    };
    let response=format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",body.len());
    let _ = tokio::time::timeout(
        Duration::from_millis(100),
        stream.write_all(response.as_bytes()),
    )
    .await;
}
async fn read_callback(
    stream: &mut TcpStream,
    host: &str,
    path: &str,
) -> Result<Zeroizing<String>, PkceError> {
    let mut bytes = Zeroizing::new(Vec::new());
    let mut chunk = Zeroizing::new([0u8; 1024]);
    loop {
        let n = stream
            .read(chunk.as_mut())
            .await
            .map_err(|_| PkceError::InvalidCallback)?;
        if n == 0 {
            return Err(PkceError::InvalidCallback);
        }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() > MAX_CALLBACK {
            return Err(PkceError::InvalidCallback);
        }
        if bytes.windows(4).any(|w| w == b"\r\n\r\n") {
            return parse_callback(&bytes, host, path);
        }
    }
}
fn decode(value: &str) -> Result<Zeroizing<String>, PkceError> {
    let mut out = Zeroizing::new(Vec::new());
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(PkceError::InvalidCallback);
                }
                let hi = (bytes[i + 1] as char)
                    .to_digit(16)
                    .ok_or(PkceError::InvalidCallback)?;
                let lo = (bytes[i + 2] as char)
                    .to_digit(16)
                    .ok_or(PkceError::InvalidCallback)?;
                i += 2;
                (hi * 16 + lo) as u8
            }
            b'+' => b' ',
            b => b,
        };
        if !(0x21..=0x7e).contains(&b) {
            return Err(PkceError::InvalidCallback);
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8(out.to_vec())
        .map(Zeroizing::new)
        .map_err(|_| PkceError::InvalidCallback)
}
fn parse_callback(bytes: &[u8], host: &str, path: &str) -> Result<Zeroizing<String>, PkceError> {
    let text = std::str::from_utf8(bytes).map_err(|_| PkceError::InvalidCallback)?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or(PkceError::InvalidCallback)?;
    if !body.is_empty() {
        return Err(PkceError::InvalidCallback);
    }
    let mut lines = head.split("\r\n");
    let parts: Vec<_> = lines
        .next()
        .ok_or(PkceError::InvalidCallback)?
        .split(' ')
        .collect();
    if parts.len() != 3 || parts[0] != "GET" || parts[2] != "HTTP/1.1" {
        return Err(PkceError::InvalidCallback);
    }
    let (target, query) = parts[1].split_once('?').ok_or(PkceError::InvalidCallback)?;
    if target != path || query.len() > 4096 || query.contains('#') {
        return Err(PkceError::InvalidCallback);
    }
    let mut seen_host = false;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(PkceError::InvalidCallback)?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.chars().any(|c| c.is_control())
        {
            return Err(PkceError::InvalidCallback);
        }
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if seen_host || value != host {
                return Err(PkceError::InvalidCallback);
            }
            seen_host = true;
        }
        if name.eq_ignore_ascii_case("transfer-encoding")
            || (name.eq_ignore_ascii_case("content-length") && value != "0")
        {
            return Err(PkceError::InvalidCallback);
        }
    }
    if !seen_host {
        return Err(PkceError::InvalidCallback);
    }
    let mut code = None;
    let mut denied = false;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').ok_or(PkceError::InvalidCallback)?;
        match k {
            "code" if code.is_none() && !denied => {
                let value = decode(v)?;
                if value.is_empty() || value.len() > 2048 {
                    return Err(PkceError::InvalidCallback);
                }
                code = Some(value);
            }
            "error" if code.is_none() && !denied => {
                let _ = decode(v)?;
                denied = true;
            }
            _ => return Err(PkceError::InvalidCallback),
        }
    }
    if denied {
        Err(PkceError::Denied)
    } else {
        code.ok_or(PkceError::InvalidCallback)
    }
}
async fn exchange(
    code: &str,
    verifier: &str,
    cancel: &Cancellation,
    expires: Instant,
) -> Result<(ApiKey, Option<String>), PkceError> {
    check(cancel, expires)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| PkceError::Transport)?;
    // Serialization body is zeroized locally; HTTP buffers belong to reqwest/rustls.
    #[derive(serde::Serialize)]
    struct ExchangeRequest<'a> {
        code: &'a str,
        code_verifier: &'a str,
        code_challenge_method: &'a str,
    }
    let body = Zeroizing::new(
        serde_json::to_vec(&ExchangeRequest {
            code,
            code_verifier: verifier,
            code_challenge_method: "S256",
        })
        .map_err(|_| PkceError::Response)?,
    );
    let operation = async {
        let mut response = client
            .post(EXCHANGE)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_vec())
            .send()
            .await
            .map_err(|_| PkceError::Transport)?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|n| n > MAX_RESPONSE as u64)
        {
            return Err(PkceError::Response);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| PkceError::Transport)? {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(PkceError::Response);
            }
            bytes.extend_from_slice(&chunk);
        }
        parse_response(&bytes)
    };
    tokio::pin!(operation);
    loop {
        tokio::select! {result=&mut operation=>return result,_=tokio::time::sleep(Duration::from_millis(25))=>check(cancel,expires)?,}
    }
}
fn parse_response(bytes: &[u8]) -> Result<(ApiKey, Option<String>), PkceError> {
    struct Secret(Zeroizing<String>);
    impl<'de> Deserialize<'de> for Secret {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            String::deserialize(deserializer).map(|value| Self(Zeroizing::new(value)))
        }
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Response {
        key: Secret,
        user_id: Option<String>,
    }
    let mut response: Response = serde_json::from_slice(bytes).map_err(|_| PkceError::Response)?;
    let key = ApiKey::new(std::mem::take(&mut *response.key.0)).map_err(|_| PkceError::Response)?;
    if response
        .user_id
        .as_ref()
        .is_some_and(|id| id.is_empty() || id.len() > 256 || id.chars().any(char::is_control))
    {
        return Err(PkceError::Response);
    }
    Ok((key, response.user_id))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn request(attempt: &Attempt, query: &str) -> String {
        format!(
            "GET {}?{query} HTTP/1.1\r\nHost: {}\r\n\r\n",
            *attempt.path, attempt.host
        )
    }
    async fn send(port: u16, request: String) -> String {
        let mut stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }
    #[test]
    fn rfc7636_s256_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
    #[tokio::test]
    async fn unpredictable_loopback_binding_has_s256_without_state_assumption() {
        let a = Attempt::bind("router".into(), 7).await.unwrap();
        let b = Attempt::bind("router".into(), 7).await.unwrap();
        assert_ne!(*a.path, *b.path);
        assert_ne!(*a.verifier, *b.verifier);
        assert_eq!(a.verifier.len(), 43);
        assert!(a.listener.local_addr().unwrap().ip().is_loopback());
        let url = reqwest::Url::parse(a.authorization_url()).unwrap();
        let pairs: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(pairs.get("code_challenge_method").unwrap(), "S256");
        assert!(!pairs.contains_key("state"));
        assert!(pairs
            .get("callback_url")
            .unwrap()
            .starts_with("http://localhost:"));
    }
    #[tokio::test]
    async fn malformed_duplicate_foreign_callbacks_are_rejected() {
        let a = Attempt::bind("router".into(), 1).await.unwrap();
        for query in [
            "code=x&code=y",
            "code=x&state=z",
            "code=%QQ",
            "code=%00",
            "code=",
            "error=denied&code=x",
        ] {
            assert!(parse_callback(request(&a, query).as_bytes(), &a.host, &a.path).is_err());
        }
        let valid = request(&a, "code=fixture");
        for invalid in [
            valid.replace("GET ", "POST "),
            valid.replace(&a.host, "evil.example"),
            valid.replace(&*a.path, "/other"),
            valid.replace("\r\n\r\n", &format!("\r\nHost: {}\r\n\r\n", a.host)),
            format!("{valid}body"),
        ] {
            assert!(parse_callback(invalid.as_bytes(), &a.host, &a.path).is_err());
        }
    }
    #[tokio::test]
    async fn actual_listener_rejects_hostile_then_accepts_one_code() {
        let a = Attempt::bind("router".into(), 1).await.unwrap();
        let port = a.listener.local_addr().unwrap().port();
        let bad = request(&a, "code=one&code=two");
        let foreign_host = request(&a, "code=synthetic").replace(&a.host, "evil.example");
        let foreign_path = request(&a, "code=synthetic").replace(&*a.path, "/wrong");
        let good = request(&a, "code=synthetic-one-use");
        let receiver = tokio::spawn(async move { a.receive().await });
        for invalid in [bad, foreign_host, foreign_path] {
            assert!(send(port, invalid).await.starts_with("HTTP/1.1 400"));
        }
        assert!(send(port, good.clone()).await.starts_with("HTTP/1.1 200"));
        assert_eq!(&*receiver.await.unwrap().unwrap(), "synthetic-one-use");
        assert!(
            TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
                .await
                .is_err(),
            "listener drops after completion; callback cannot replay"
        );
    }
    #[tokio::test]
    async fn cancelled_and_expired_listener_never_yields_code() {
        let a = Attempt::bind("router".into(), 1).await.unwrap();
        a.cancellation_handle().cancel();
        assert_eq!(a.receive().await.err(), Some(PkceError::Cancelled));
        let mut a = Attempt::bind("router".into(), 1).await.unwrap();
        a.expires = Instant::now();
        assert_eq!(a.receive().await.err(), Some(PkceError::Expired));
    }
    #[tokio::test]
    async fn oversized_listener_request_does_not_authorize() {
        let a = Attempt::bind("router".into(), 1).await.unwrap();
        let port = a.listener.local_addr().unwrap().port();
        let cancel = a.cancellation_handle();
        let receiver = tokio::spawn(async move { a.receive().await });
        let mut stream = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        stream
            .write_all(&vec![b'x'; MAX_CALLBACK + 1])
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 400"));
        cancel.cancel();
        assert_eq!(receiver.await.unwrap().err(), Some(PkceError::Cancelled));
    }
    fn provisioned() -> ProvisionedKey {
        ProvisionedKey {
            key: ApiKey::new("sk-synthetic-never-live".into()).unwrap(),
            user_id: Some("account-a".into()),
            binding: Binding {
                profile_id: "router".into(),
                generation: 1,
            },
            cancel: Cancellation(Arc::new(AtomicBool::new(false))),
            expires: Instant::now() + LIFETIME,
        }
    }
    #[test]
    fn stale_or_wrong_account_key_never_leaves_native_attempt() {
        let p = provisioned();
        let current = Binding {
            profile_id: "router".into(),
            generation: 2,
        };
        assert_eq!(p.into_key(&current, None).err(), Some(PkceError::Cancelled));
        let p = provisioned();
        let current = p.binding.clone();
        p.cancel.cancel();
        assert_eq!(p.into_key(&current, None).err(), Some(PkceError::Cancelled));
        assert_eq!(
            provisioned().into_key(&current, Some("account-b")).err(),
            Some(PkceError::AccountMismatch)
        );
        let mut p = provisioned();
        p.user_id = None;
        assert_eq!(
            p.into_key(&current, Some("account-a")).err(),
            Some(PkceError::AccountMismatch)
        );
        assert!(provisioned().into_key(&current, Some("account-a")).is_ok());
    }
    #[test]
    fn closed_exchange_response_parser() {
        assert!(parse_response(br#"{"key":"sk-synthetic-never-live","user_id":null}"#).is_ok());
        for response in [
            br#"{"key":"sk-synthetic-never-live","user_id":null,"access_token":"secret"}"#
                .as_slice(),
            br#"{"key":"tiny","user_id":null}"#,
            br#"{"key":"sk-synthetic-never-live","user_id":"a","key":"duplicate"}"#,
        ] {
            assert!(parse_response(response).is_err());
        }
    }
}
