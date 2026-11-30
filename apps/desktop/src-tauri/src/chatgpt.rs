use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use jargon_direct_api::ErrorCode;
use reqwest::{Client, Url};
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use zeroize::{Zeroize, Zeroizing};

mod inference;
pub(crate) use inference::RewriteFailure;

const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const SERVICE: &str = "com.jargon.desktop.providers.chatgpt";
const MAX_BODY: usize = 64 * 1024;

#[derive(Clone)]
struct Endpoints {
    issuer: String,
    authorize: String,
    token: String,
    jwks: String,
    discovery: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            issuer: ISSUER.into(),
            authorize: format!("{ISSUER}/api/accounts/authorize"),
            token: format!("{ISSUER}/api/accounts/oauth/token"),
            jwks: format!("{ISSUER}/.well-known/jwks.json"),
            discovery: format!("{ISSUER}/.well-known/openid-configuration"),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Profile {
    host_id: String,
    client_id: String,
    subject: String,
    email: Option<String>,
    access_token: String,
    refresh_token: String,
    id_token: String,
    scopes: String,
    expires_at: u64,
    /// The sign-in reply did not state its scope, so the requested scope was taken as granted
    /// (RFC 6749 §5.1). A later refusal then most likely means plan use was not granted.
    #[serde(default)]
    scope_assumed: bool,
}

#[derive(Serialize, Deserialize)]
struct Registration {
    client_id: String,
    subject: String,
    email: Option<String>,
}

impl Drop for Profile {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    id_token: String,
    /// RFC 6749 §5.1 lets the server leave this out when it granted exactly the scope asked for.
    #[serde(default)]
    scope: Option<String>,
    token_type: String,
    expires_in: u64,
}

/// Why a saved item could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// Keychain is locked, or access to the item was denied. Also what every read returns
    /// where there is no Keychain (any platform but macOS): the store is unsupported there.
    Locked,
    /// The item is stored but is not something this version can read.
    Unreadable,
}

impl From<ReadError> for String {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Locked => {
                "The ChatGPT Keychain item is unavailable. Unlock Keychain and retry.".into()
            }
            ReadError::Unreadable => {
                "The saved ChatGPT sign-in cannot be read. Sign in again to replace it, or remove it."
                    .into()
            }
        }
    }
}

trait Store: Send + Sync {
    fn load(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, ReadError>;
    fn save(&self, account: &str, bytes: &[u8]) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<(), String>;
    /// Whether the item is stored, without reading its secret. Stores that cannot tell
    /// without reading fall back to a read.
    fn exists(&self, account: &str) -> Result<bool, ReadError> {
        Ok(self.load(account)?.is_some())
    }
    /// Lets the next read try the store again after it was found locked.
    fn forget_locks(&self) {}
}

/// Remembers, per item, that a read found the store locked, and answers later reads of that
/// item with `Locked` without asking the store again. The pane polls the status every second;
/// without this each poll could raise a new Keychain prompt. Only a user action (Try again,
/// sign in, sign out) clears it, as does a successful save.
struct RememberLocked<S> {
    inner: S,
    locked: Mutex<std::collections::HashSet<String>>,
}

impl<S> RememberLocked<S> {
    fn new(inner: S) -> Self {
        Self {
            inner,
            locked: Mutex::new(Default::default()),
        }
    }

    fn is_locked(&self, account: &str) -> bool {
        self.locked
            .lock()
            .is_ok_and(|locked| locked.contains(account))
    }
}

impl<S: Store> Store for RememberLocked<S> {
    fn load(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, ReadError> {
        if self.is_locked(account) {
            return Err(ReadError::Locked);
        }
        let read = self.inner.load(account);
        if matches!(read, Err(ReadError::Locked)) {
            if let Ok(mut locked) = self.locked.lock() {
                locked.insert(account.to_owned());
            }
        }
        read
    }
    fn save(&self, account: &str, bytes: &[u8]) -> Result<(), String> {
        self.inner.save(account, bytes)?;
        self.forget_locks();
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.inner.delete(account)
    }
    fn exists(&self, account: &str) -> Result<bool, ReadError> {
        self.inner.exists(account)
    }
    fn forget_locks(&self) {
        if let Ok(mut locked) = self.locked.lock() {
            locked.clear();
        }
    }
}

/// The macOS Keychain, with the saved sign-in kept in memory after its first read, so a
/// session reads the secret once (one access check) instead of on every request. Writes go
/// to memory first, so a refreshed token keeps working in this run even if Keychain is
/// locked at that moment.
///
/// Access: the item lives in the login (file-based) Keychain and trusts the app by its
/// designated requirement, which for the Apple Development build is the bundle identifier plus
/// the signing certificate (not the code hash), so one "Always Allow" survives rebuilds. There
/// is deliberately no keychain access group: that needs a provisioning profile this app does
/// not ship, and nothing else shares these items.
#[derive(Default)]
struct Keychain {
    cache: Mutex<std::collections::HashMap<String, Zeroizing<Vec<u8>>>>,
}

impl Keychain {
    fn remember(&self, account: &str, bytes: Option<&[u8]>) {
        if let Ok(mut cache) = self.cache.lock() {
            match bytes {
                Some(bytes) => {
                    cache.insert(account.to_owned(), Zeroizing::new(bytes.to_vec()));
                }
                None => {
                    cache.remove(account);
                }
            }
        }
    }
}

impl Store for Keychain {
    fn load(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, ReadError> {
        if let Some(bytes) = self
            .cache
            .lock()
            .ok()
            .and_then(|cache| cache.get(account).cloned())
        {
            return Ok(Some(bytes));
        }
        #[cfg(target_os = "macos")]
        {
            match security_framework::passwords::get_generic_password(SERVICE, account) {
                Ok(bytes) => {
                    self.remember(account, Some(&bytes));
                    Ok(Some(Zeroizing::new(bytes)))
                }
                Err(error) if error.code() == -25300 => Ok(None),
                Err(_) => Err(ReadError::Locked),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = account;
            Err(ReadError::Locked)
        }
    }

    fn exists(&self, account: &str) -> Result<bool, ReadError> {
        if self
            .cache
            .lock()
            .is_ok_and(|cache| cache.contains_key(account))
        {
            return Ok(true);
        }
        #[cfg(target_os = "macos")]
        {
            // An attributes-only search never asks the Keychain to release the secret, so
            // it cannot raise an access prompt.
            use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
            match ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(SERVICE)
                .account(account)
                .limit(Limit::Max(1))
                .load_attributes(true)
                .search()
            {
                Ok(found) => Ok(!found.is_empty()),
                Err(error) if error.code() == -25300 => Ok(false),
                Err(_) => Err(ReadError::Locked),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = account;
            Err(ReadError::Locked)
        }
    }

    fn save(&self, account: &str, bytes: &[u8]) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.remember(account, Some(bytes));
            security_framework::passwords::set_generic_password(SERVICE, account, bytes)
                .map_err(|_| "Could not save ChatGPT credentials to Keychain.".to_string())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (account, bytes);
            Err("ChatGPT Keychain storage requires macOS.".into())
        }
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.remember(account, None);
            match security_framework::passwords::delete_generic_password(SERVICE, account) {
                Ok(()) => Ok(()),
                Err(error) if error.code() == -25300 => Ok(()),
                Err(_) => Err("Could not remove ChatGPT credentials from Keychain.".into()),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = account;
            Err("ChatGPT Keychain storage requires macOS.".into())
        }
    }
}

fn random() -> Result<String, String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| "Secure randomness unavailable.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes.as_ref()))
}

fn now() -> Result<u64, String> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| "System clock unavailable.".into())
}

fn read_profile(store: &dyn Store) -> Result<Option<Profile>, ReadError> {
    store
        .load("connection")?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| ReadError::Unreadable))
        .transpose()
}

/// A saved item that cannot be parsed counts as absent, so a new sign-in replaces it. A
/// locked Keychain stays an error: nothing new could be saved there either.
fn replaceable<T>(read: Result<Option<T>, ReadError>) -> Result<Option<T>, ReadError> {
    match read {
        Err(ReadError::Unreadable) => Ok(None),
        other => other,
    }
}

fn save_profile(store: &dyn Store, profile: &Profile) -> Result<(), String> {
    let bytes = Zeroizing::new(
        serde_json::to_vec(profile).map_err(|_| "Cannot encode ChatGPT connection.")?,
    );
    store.save("connection", &bytes)
}

fn read_registration(store: &dyn Store) -> Result<Option<Registration>, ReadError> {
    store
        .load("registration")?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| ReadError::Unreadable))
        .transpose()
}

fn save_registration(store: &dyn Store, profile: &Profile) -> Result<(), String> {
    let bytes = serde_json::to_vec(&Registration {
        client_id: profile.client_id.clone(),
        subject: profile.subject.clone(),
        email: profile.email.clone(),
    })
    .map_err(|_| "Cannot encode ChatGPT registration.")?;
    store.save("registration", &bytes)
}

/// This Mac's host ID, created on first use. One that cannot be read is replaced like a
/// missing one, so a damaged item never blocks signing in.
fn host_id(store: &dyn Store) -> Result<String, String> {
    if let Some(value) = store.load("host")?.and_then(|bytes| {
        std::str::from_utf8(&bytes)
            .ok()
            .filter(|value| {
                value
                    .strip_prefix("urn:uuid:")
                    .and_then(|uuid| uuid::Uuid::parse_str(uuid).ok())
                    .is_some()
            })
            .map(str::to_owned)
    }) {
        return Ok(value);
    }
    let value = format!("urn:uuid:{}", uuid::Uuid::new_v4());
    store.save("host", value.as_bytes())?;
    Ok(value)
}

struct Attempt {
    listener: TcpListener,
    redirect_uri: String,
    state: String,
    nonce: String,
    verifier: Zeroizing<String>,
    client_id: Option<String>,
    previous_subject: Option<String>,
    authorization_url: Zeroizing<String>,
}

impl Attempt {
    async fn begin(store: &dyn Store, endpoints: &Endpoints) -> Result<Self, String> {
        // OpenAI's documented example redirect uses port 1455; prefer it, then
        // fall back to an ephemeral loopback port.
        let listener = match TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 1455)).await {
            Ok(listener) => listener,
            Err(_) => TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
                .await
                .map_err(|_| "Cannot start the local sign-in callback.")?,
        };
        let redirect_uri = format!(
            "http://127.0.0.1:{}/auth/callback",
            listener
                .local_addr()
                .map_err(|_| "Callback unavailable.")?
                .port()
        );
        let state = random()?;
        let nonce = random()?;
        let verifier = Zeroizing::new(random()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let old = replaceable(read_profile(store))?;
        let registration = replaceable(read_registration(store))?;
        let client_id = old
            .as_ref()
            .map(|profile| profile.client_id.clone())
            .or_else(|| {
                registration
                    .as_ref()
                    .map(|profile| profile.client_id.clone())
            });
        let previous_subject = old
            .as_ref()
            .map(|profile| profile.subject.clone())
            .or_else(|| registration.as_ref().map(|profile| profile.subject.clone()));
        let mut url =
            Url::parse(&endpoints.authorize).map_err(|_| "Authorization endpoint unavailable.")?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair(
                    "client_id",
                    client_id.as_deref().unwrap_or("dynamic_agent_client"),
                )
                .append_pair("ext_agent_host_id", &host_id(store)?)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("scope", SCOPES)
                .append_pair("resource", RESOURCE)
                .append_pair("state", &state)
                .append_pair("nonce", &nonce)
                .append_pair("code_challenge_method", "S256")
                .append_pair("code_challenge", &challenge);
            if client_id.is_none() {
                query.append_pair("agent_name_hint", "Jargon");
            } else if let Some(profile) = &old {
                query.append_pair("id_token_hint", &profile.id_token);
                if let Some(email) = &profile.email {
                    query.append_pair("login_hint", email);
                }
            }
        }
        Ok(Self {
            listener,
            redirect_uri,
            state,
            nonce,
            verifier,
            client_id,
            previous_subject,
            authorization_url: Zeroizing::new(url.into()),
        })
    }

    fn callback(&self, target: &str) -> Result<(String, String), String> {
        let url = Url::parse(&format!("http://127.0.0.1{target}"))
            .map_err(|_| "Invalid sign-in callback.")?;
        if url.path() != "/auth/callback" || url.fragment().is_some() {
            return Err("Invalid sign-in callback.".into());
        }
        let pairs: Vec<_> = url.query_pairs().collect();
        if ["state", "code", "client_id", "error"]
            .iter()
            .any(|key| pairs.iter().filter(|(name, _)| name == key).count() > 1)
        {
            return Err("Ambiguous sign-in callback.".into());
        }
        let param = |key: &str| {
            pairs
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.to_string())
        };
        if param("state").as_deref() != Some(&self.state) {
            return Err("Sign-in state did not match. Start again.".into());
        }
        if param("error").is_some() {
            return Err("ChatGPT sign-in or plan permission was declined.".into());
        }
        let issued = match (&self.client_id, param("client_id")) {
            (Some(expected), Some(actual)) if expected != &actual => {
                return Err("ChatGPT client registration changed. Sign-in rejected.".into())
            }
            (Some(expected), _) => expected.clone(),
            (None, Some(actual)) if actual.starts_with("oaiapp_") && actual.len() <= 256 => actual,
            _ => return Err("ChatGPT did not issue a client registration.".into()),
        };
        let code = param("code")
            .filter(|code| !code.is_empty() && code.len() <= 4096)
            .ok_or("ChatGPT did not return an authorization code.")?;
        Ok((issued, code))
    }

    async fn wait(&self, cancelled: &AtomicBool) -> Result<(String, String), String> {
        let expires = tokio::time::sleep(Duration::from_secs(300));
        tokio::pin!(expires);
        let mut cancel_poll = tokio::time::interval(Duration::from_millis(100));
        loop {
            let (mut socket, peer) = tokio::select! {
                result = self.listener.accept() => result.map_err(|_| "Callback listener failed.")?,
                _ = &mut expires => return Err("ChatGPT sign-in expired.".into()),
                _ = cancel_poll.tick() => {
                    if cancelled.load(Ordering::Acquire) {
                        return Err("ChatGPT sign-in cancelled.".into());
                    }
                    continue;
                }
            };
            if cancelled.load(Ordering::Acquire) {
                return Err("ChatGPT sign-in cancelled.".into());
            }
            if !peer.ip().is_loopback() {
                continue;
            }
            let mut bytes = [0u8; 8192];
            let count = tokio::time::timeout(Duration::from_secs(3), async {
                let mut count = 0;
                while count < bytes.len() {
                    let read = socket
                        .read(&mut bytes[count..])
                        .await
                        .map_err(|_| "Callback unreadable.")?;
                    if read == 0 {
                        break;
                    }
                    count += read;
                    if bytes[..count]
                        .windows(4)
                        .any(|window| window == b"\r\n\r\n")
                    {
                        break;
                    }
                }
                Ok::<usize, String>(count)
            })
            .await
            .map_err(|_| "Callback timed out.")??;
            let request =
                std::str::from_utf8(&bytes[..count]).map_err(|_| "Callback unreadable.")?;
            let mut first = request.lines().next().unwrap_or("").split(' ');
            let callback_port = self
                .listener
                .local_addr()
                .map_err(|_| "Callback unavailable.")?
                .port();
            let valid = first.next() == Some("GET")
                && request.ends_with("\r\n\r\n")
                && request
                    .lines()
                    .filter(|line| line.to_ascii_lowercase().starts_with("host:"))
                    .count()
                    == 1
                && request.lines().any(|line| {
                    // lines() has already stripped the trailing \r.
                    line.eq_ignore_ascii_case(&format!("Host: 127.0.0.1:{callback_port}"))
                });
            let path = first.next().unwrap_or("");
            let valid = valid && first.next() == Some("HTTP/1.1") && first.next().is_none();
            let result = if valid {
                self.callback(path)
            } else {
                Err("Invalid callback method.".into())
            };
            let (status, body) = if result.is_ok() {
                ("200 OK", "Return to Jargon to finish sign-in.")
            } else {
                ("400 Bad Request", "Sign-in was not accepted")
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            if valid && path.starts_with("/auth/callback?") {
                return result;
            }
        }
    }
}

async fn bounded(response: reqwest::Response) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BODY as u64)
    {
        return Err("Provider response was too large.".into());
    }
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Provider response interrupted.")?
    {
        if body.len().saturating_add(chunk.len()) > MAX_BODY {
            return Err("Provider response was too large.".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn verified_identity(
    id_token: &str,
    jwks: &[u8],
    issuer: &str,
    client_id: &str,
    nonce: &str,
    clock: u64,
) -> Result<(String, Option<String>), String> {
    let parts: Vec<_> = id_token.split('.').collect();
    if parts.len() != 3 {
        return Err("Invalid identity token.".into());
    }
    let header: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[0])
            .map_err(|_| "Invalid identity token.")?,
    )
    .map_err(|_| "Invalid identity token.")?;
    let claims: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| "Invalid identity token.")?,
    )
    .map_err(|_| "Invalid identity token.")?;
    if header["alg"] != "RS256" || header["typ"].as_str().is_some_and(|kind| kind != "JWT") {
        return Err("Unsupported identity signature.".into());
    }
    let keys: Value = serde_json::from_slice(jwks).map_err(|_| "Identity key set unreadable.")?;
    let kid = header["kid"].as_str().ok_or("Identity key missing.")?;
    let key = keys["keys"]
        .as_array()
        .and_then(|keys| {
            keys.iter().find(|key| {
                key["kid"] == kid
                    && key["kty"] == "RSA"
                    && key["use"].as_str().is_none_or(|usage| usage == "sig")
            })
        })
        .ok_or("Identity signing key not found.")?;
    let decode = |field: &str| {
        URL_SAFE_NO_PAD
            .decode(key[field].as_str().ok_or("Invalid identity signing key.")?)
            .map_err(|_| "Invalid identity signing key.".to_string())
    };
    let n = decode("n")?;
    let e = decode("e")?;
    let signature = URL_SAFE_NO_PAD
        .decode(parts[2])
        .map_err(|_| "Invalid identity signature.")?;
    RsaPublicKeyComponents { n: &n, e: &e }
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
            &signature,
        )
        .map_err(|_| "Identity signature rejected.")?;
    let audience = &claims["aud"];
    if claims["iss"] != issuer
        || !(audience == client_id
            || audience
                .as_array()
                .is_some_and(|values| values.len() == 1 && values[0] == client_id))
        || claims["nonce"] != nonce
        || claims["exp"].as_u64().is_none_or(|exp| exp <= clock)
        || claims["nbf"].as_u64().is_some_and(|nbf| nbf > clock)
    {
        return Err("ChatGPT identity claims did not match this attempt.".into());
    }
    let subject = claims["sub"]
        .as_str()
        .filter(|value| !value.is_empty())
        .ok_or("Identity subject missing.")?;
    Ok((subject.into(), claims["email"].as_str().map(str::to_owned)))
}

async fn exchange(
    client: &Client,
    endpoints: &Endpoints,
    attempt: &Attempt,
    issued: &str,
    code: &str,
    store: &dyn Store,
) -> Result<Profile, String> {
    let response = client
        .post(&endpoints.token)
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", issued),
            ("code", code),
            ("code_verifier", attempt.verifier.as_str()),
            ("redirect_uri", attempt.redirect_uri.as_str()),
            ("resource", RESOURCE),
        ])
        .send()
        .await
        .map_err(|_| "ChatGPT token exchange unavailable.")?;
    if !response.status().is_success() {
        return Err("ChatGPT token exchange rejected. Start a new sign-in attempt.".into());
    }
    let token: TokenResponse = serde_json::from_slice(&bounded(response).await?)
        .map_err(|_| "ChatGPT token response invalid.")?;
    if token.token_type != "Bearer"
        || token.refresh_token.is_empty()
        || token.access_token.is_empty()
        || token.expires_in == 0
    {
        return Err("ChatGPT token response incomplete.".into());
    }
    let keys = client
        .get(&endpoints.jwks)
        .send()
        .await
        .map_err(|_| "ChatGPT identity keys unavailable.")?;
    if !keys.status().is_success() {
        return Err("ChatGPT identity keys unavailable.".into());
    }
    let (subject, email) = verified_identity(
        &token.id_token,
        &bounded(keys).await?,
        &endpoints.issuer,
        issued,
        &attempt.nonce,
        now()?,
    )?;
    if attempt
        .previous_subject
        .as_ref()
        .is_some_and(|previous| previous != &subject)
    {
        return Err("A different ChatGPT account returned. Connection was not replaced.".into());
    }
    let profile = Profile {
        host_id: host_id(store)?,
        client_id: issued.into(),
        subject,
        email,
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        id_token: token.id_token,
        scope_assumed: token.scope.is_none(),
        scopes: token.scope.unwrap_or_else(|| SCOPES.into()),
        expires_at: now()?.saturating_add(token.expires_in),
    };
    if !has_scope(&profile.scopes, "chatgpt.tokens.use.direct") {
        return Err("ChatGPT plan usage was not granted. Enable it in ChatGPT settings or use another provider.".into());
    }
    Ok(profile)
}

/// Whether a saved sign-in can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SavedState {
    /// Readable, or nothing saved.
    Ok,
    /// Keychain is locked or denied access: the sign-in may be fine, so nothing removes it.
    Locked,
    /// Stored but not readable by this version: it can only be replaced or removed.
    Damaged,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    phase: String,
    connected_account: Option<String>,
    plan_usage: bool,
    error: Option<String>,
    selected_model: Option<String>,
    /// The provider ended this sign-in (revoked or no longer renewable): the one thing the
    /// user must do is "Sign in again". A passing network or server problem never sets it.
    needs_reauth: bool,
    /// Whether the saved sign-in could be read. Locked: unlock Keychain and try again.
    /// Damaged: sign in to replace it, or remove it.
    saved_state: SavedState,
}

/// A refresh token to revoke at the provider once this Mac has forgotten the sign-in.
struct Revocation {
    client_id: String,
    refresh_token: Zeroizing<String>,
}

/// What signing out left to do after deleting the saved sign-in.
enum Forgotten {
    /// Nothing: there was no sign-in, or it held no refresh token.
    Done,
    Revoke(Revocation),
    /// The item was damaged, so its token cannot be revoked from here.
    Unread,
}

pub(crate) use inference::image_input;

pub struct ChatgptState {
    store: Arc<dyn Store>,
    endpoints: Endpoints,
    client: Client,
    pending: Mutex<Option<Arc<AtomicBool>>>,
    error: Mutex<Option<String>>,
    selected_model: Mutex<Option<String>>,
    revision: std::sync::atomic::AtomicU32,
    /// Time budget for one rewrite; tests shorten it.
    budget: inference::Budget,
    /// The model list fetched on key-down, so a rewrite need not fetch it.
    catalog_cache: inference::CatalogCache,
    prewarming: AtomicBool,
    /// The last rewrite failure's own words, handed to the review once.
    last_failure: Mutex<Option<String>>,
    /// Which models the catalog said take image input, from its latest fetch.
    image_models: Mutex<std::collections::BTreeMap<String, bool>>,
    /// Set when a refresh or an API call proved the provider ended the sign-in; cleared by
    /// the next successful refresh or sign-in.
    needs_reauth: AtomicBool,
    /// Fingerprint of the refresh token the provider refused. While it is still the saved
    /// one, no further refresh is attempted (it would be refused again): the user is asked
    /// once to sign in again, and a new sign-in brings a different token.
    refused_refresh: Mutex<Option<[u8; 32]>>,
    /// Held by a token renewal, a sign-in's save and a sign-out, so none of them writes over
    /// another.
    refresh_lock: tokio::sync::Mutex<()>,
    /// Bumped by every sign-in and sign-out. A renewal or a model check that began under an
    /// older epoch never saves what it found.
    sign_in_epoch: AtomicU64,
    /// Set when this run found the saved sign-in damaged; cleared by a sign-in or sign-out.
    damaged: AtomicBool,
    /// The provider's explanation for its last refusal that was not about the token
    /// (an account or region not permitted): shown once in the status, sign-in untouched.
    refusal: Mutex<Option<String>>,
    /// Bumped on sign-out and disconnect; an in-flight rewrite stops when it changes.
    abort: tokio::sync::watch::Sender<u64>,
}

/// A model the account's catalog offered, and the sign-in it was checked against.
pub(crate) struct OfferedModel {
    slug: String,
    epoch: u64,
}

impl Default for ChatgptState {
    #[expect(
        clippy::expect_used,
        reason = "a client with fixed timeouts and no redirects fails only if the TLS backend cannot start, and the app cannot run without it"
    )]
    fn default() -> Self {
        Self {
            store: Arc::new(RememberLocked::new(Keychain::default())),
            endpoints: Endpoints::default(),
            client: Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                // Keeps the TLS connection between dictations. An idle one is dropped after
                // 45 s, which is meant to be before a typical server closes it; a connection
                // the server closed sooner fails on reuse and the request reports it.
                .pool_idle_timeout(Duration::from_secs(45))
                .tcp_keepalive(Duration::from_secs(30))
                .build()
                .expect("HTTP client"),
            pending: Mutex::new(None),
            error: Mutex::new(None),
            selected_model: Mutex::new(None),
            revision: std::sync::atomic::AtomicU32::new(1),
            budget: inference::Budget::default(),
            catalog_cache: inference::CatalogCache::default(),
            prewarming: AtomicBool::new(false),
            last_failure: Mutex::new(None),
            image_models: Mutex::new(Default::default()),
            needs_reauth: AtomicBool::new(false),
            refused_refresh: Mutex::new(None),
            refresh_lock: tokio::sync::Mutex::new(()),
            sign_in_epoch: AtomicU64::new(0),
            damaged: AtomicBool::new(false),
            refusal: Mutex::new(None),
            abort: tokio::sync::watch::channel(0).0,
        }
    }
}

impl ChatgptState {
    /// Whether a saved ChatGPT sign-in exists, without reading its tokens (no Keychain
    /// access prompt). Used to restore the chosen route at launch.
    pub(crate) fn sign_in_saved(&self) -> bool {
        !self.damaged.load(Ordering::Acquire) && self.store.exists("connection").unwrap_or(false)
    }

    fn epoch(&self) -> u64 {
        self.sign_in_epoch.load(Ordering::Acquire)
    }

    /// Reads the saved sign-in, remembering for this run whether it was damaged.
    fn read_saved(&self) -> Result<Option<Profile>, ReadError> {
        let read = read_profile(self.store.as_ref());
        match &read {
            Ok(_) => self.damaged.store(false, Ordering::Release),
            Err(ReadError::Unreadable) => self.damaged.store(true, Ordering::Release),
            Err(ReadError::Locked) => {}
        }
        read
    }

    fn set_refusal(&self, message: Option<String>) {
        if let Ok(mut refusal) = self.refusal.lock() {
            *refusal = message;
        }
    }

    /// Stops any rewrite in flight.
    pub(crate) fn abort_requests(&self) {
        self.abort
            .send_modify(|count| *count = count.wrapping_add(1));
    }

    /// Takes a model chosen in an earlier run as the selection. Whether the account still
    /// offers it is checked on first use, against the live catalog.
    pub(crate) fn restore_selection(&self, model: &str) {
        if let Ok(mut selected) = self.selected_model.lock() {
            *selected = Some(model.to_owned());
        }
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn needs_reauth(&self) -> bool {
        self.needs_reauth.load(Ordering::Acquire)
    }

    fn remember_refused(&self, refresh_token: &str) {
        if let Ok(mut refused) = self.refused_refresh.lock() {
            *refused = Some(Sha256::digest(refresh_token.as_bytes()).into());
        }
    }

    fn refused(&self, refresh_token: &str) -> bool {
        let digest: [u8; 32] = Sha256::digest(refresh_token.as_bytes()).into();
        self.refused_refresh
            .lock()
            .is_ok_and(|refused| refused.as_ref() == Some(&digest))
    }

    /// Remembers the catalog's image-input metadata for the selected-model lookup.
    pub(super) fn record_image_input(&self, models: &[inference::Model]) {
        if let Ok(mut known) = self.image_models.lock() {
            known.clear();
            for model in models {
                if let Some(supported) = model.image_input {
                    known.insert(model.slug.clone(), supported);
                }
            }
        }
    }

    /// Whether the selected model takes images, as the ChatGPT catalog last said; `None` when
    /// it has not said (not fetched yet, or no modalities listed): treated as text-only.
    pub(crate) fn selected_image_input(&self) -> Option<bool> {
        let model = self.model().ok()?;
        self.image_models.lock().ok()?.get(&model).copied()
    }

    pub(crate) fn model(&self) -> Result<String, String> {
        self.selected_model
            .lock()
            .map_err(|_| String::from("ChatGPT model selection unavailable."))?
            .clone()
            .ok_or_else(|| "Choose a ChatGPT model first.".into())
    }

    pub(crate) fn connection(&self) -> Result<jargon_compose::Connection, String> {
        self.plan_connection().map_err(|failure| failure.message)
    }

    /// The saved sign-in, if it is readable and grants plan use.
    fn plan_profile(&self) -> Result<Profile, RewriteFailure> {
        let profile = self.read_saved()?.ok_or_else(|| {
            RewriteFailure::before(
                ErrorCode::Disconnected,
                "Connect ChatGPT before selecting it for rewriting.",
            )
        })?;
        if !has_scope(&profile.scopes, "chatgpt.tokens.use.direct")
            || profile.refresh_token.is_empty()
        {
            return Err(RewriteFailure::before(
                ErrorCode::Authentication,
                "ChatGPT plan usage is not authorized.",
            ));
        }
        Ok(profile)
    }

    /// The connection for the selected model, or the typed reason there is none.
    pub(crate) fn plan_connection(&self) -> Result<jargon_compose::Connection, RewriteFailure> {
        let profile = self.plan_profile()?;
        let model = self
            .model()
            .map_err(|message| RewriteFailure::before(ErrorCode::UnavailableModel, message))?;
        let revision = self.revision.load(Ordering::Acquire);
        Ok(jargon_compose::Connection {
            connection_profile_id: profile.host_id.clone(),
            model_profile_revision: revision,
            tokenizer_revision: "chatgpt-plan-v1".into(),
            approved_origin: RESOURCE.into(),
            credential_reference: Some(profile.client_id.clone()),
            route_consent_reference: format!("chatgpt-plan:{revision}:{model}"),
            context_tokens: jargon_direct_api::CONTEXT_TOKENS,
            output_tokens: jargon_direct_api::OUTPUT_TOKENS,
        })
    }

    /// The account's model catalog, reusing one fetched in the last few minutes.
    pub(crate) async fn models(&self) -> Result<Vec<inference::Model>, String> {
        inference::models(self)
            .await
            .map_err(|failure| failure.message)
    }

    /// Checks that the account's catalog offers `model`. It may go to the network (and take
    /// the refresh lock to renew the token), so the caller runs it before reserving the
    /// session; the answer is only good for the sign-in it was checked against.
    pub(crate) async fn check_offered(&self, model: &str) -> Result<OfferedModel, String> {
        let epoch = self.epoch();
        if self.models().await?.iter().any(|item| item.slug == model) {
            Ok(OfferedModel {
                slug: model.to_owned(),
                epoch,
            })
        } else {
            Err("This model is not available to the selected ChatGPT account.".into())
        }
    }

    /// Makes the offered model the selection, only while the sign-in it was checked against
    /// is still the saved one and still grants plan use. Sign-out bumps the epoch while
    /// holding the selection, so it cannot land between this check and the write.
    pub(crate) fn set_model(&self, offered: OfferedModel) -> Result<(), String> {
        self.plan_profile().map_err(|failure| failure.message)?;
        let mut selected = self
            .selected_model
            .lock()
            .map_err(|_| "ChatGPT model selection unavailable.")?;
        if self.epoch() != offered.epoch {
            return Err("ChatGPT sign-in changed. Choose the model again.".into());
        }
        *selected = Some(offered.slug);
        self.revision.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    pub(crate) async fn rewrite(
        &self,
        model: &str,
        input: serde_json::Value,
        before_send: impl FnOnce() -> bool,
    ) -> Result<String, RewriteFailure> {
        inference::rewrite(self, model, input, before_send).await
    }

    /// Key-down: refresh the token if it is near expiry and fetch the model list
    /// ahead of the rewrite. Does nothing without a ChatGPT sign-in.
    pub(crate) async fn prewarm(&self) {
        inference::prewarm(self).await
    }

    /// Remembers why the last rewrite failed, in the provider's own words.
    pub(crate) fn record_failure(&self, message: Option<String>) {
        if let Ok(mut last) = self.last_failure.lock() {
            *last = message;
        }
    }

    /// The last failure's text, once.
    pub(crate) fn take_failure(&self) -> Option<String> {
        self.last_failure
            .lock()
            .ok()
            .and_then(|mut last| last.take())
    }

    fn clear_selection(&self) {
        self.catalog_cache.clear();
        if let Ok(mut selected) = self.selected_model.lock() {
            *selected = None;
        }
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    fn status(&self) -> Result<Status, String> {
        let (profile, saved_state) = match self.read_saved() {
            Ok(profile) => (profile, SavedState::Ok),
            Err(ReadError::Locked) => (None, SavedState::Locked),
            Err(ReadError::Unreadable) => (None, SavedState::Damaged),
        };
        let pending = self
            .pending
            .lock()
            .map_err(|_| "Sign-in state unavailable.")?
            .is_some();
        Ok(Status {
            phase: if pending {
                "signing_in"
            } else if profile.as_ref().is_some_and(|profile| {
                // An expired access token is refreshed transparently on use, so a
                // stored refresh token still counts as connected.
                !profile.access_token.is_empty()
                    && (profile.expires_at > now().unwrap_or(u64::MAX)
                        || !profile.refresh_token.is_empty())
            }) {
                "connected"
            } else {
                "disconnected"
            }
            .into(),
            connected_account: profile.as_ref().and_then(|profile| profile.email.clone()),
            plan_usage: profile
                .as_ref()
                .is_some_and(|profile| has_scope(&profile.scopes, "chatgpt.tokens.use.direct")),
            // A failed sign-in's own reason comes first; the saved item's state is reported
            // separately, in `saved_state`.
            error: match self
                .error
                .lock()
                .map_err(|_| "Sign-in state unavailable.")?
                .clone()
            {
                Some(error) => Some(error),
                None if profile.is_some() => self
                    .refusal
                    .lock()
                    .map_err(|_| "Sign-in state unavailable.")?
                    .clone(),
                None => None,
            },
            selected_model: self
                .selected_model
                .lock()
                .map_err(|_| "ChatGPT model selection unavailable.")?
                .clone(),
            needs_reauth: self.needs_reauth() && profile.is_some(),
            saved_state,
        })
    }

    /// "Try again" after unlocking Keychain: reads the saved sign-in afresh.
    fn retry(&self) -> Result<Status, String> {
        self.store.forget_locks();
        self.status()
    }

    async fn sign_in(&self) -> Result<Status, String> {
        // Signing in again (after a revocation, or any time) must not unchoose the model.
        let had_selection = self
            .selected_model
            .lock()
            .is_ok_and(|model| model.is_some());
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| "Sign-in state unavailable.")?;
            if pending.is_some() {
                return Err("ChatGPT sign-in already in progress.".into());
            }
            *pending = Some(cancelled.clone());
        }
        self.store.forget_locks();
        let result = async {
            let attempt = Attempt::begin(self.store.as_ref(), &self.endpoints).await?;
            #[cfg(target_os = "macos")]
            {
                if !std::process::Command::new("/usr/bin/open")
                    .arg(attempt.authorization_url.as_str())
                    .status()
                    .map_err(|_| "Could not open the system browser.")?
                    .success()
                {
                    return Err("Could not open the system browser.".into());
                }
            }
            #[cfg(not(target_os = "macos"))]
            return Err("System browser sign-in requires macOS.".into());
            let (issued, code) = attempt.wait(&cancelled).await?;
            if cancelled.load(Ordering::Acquire) {
                return Err("ChatGPT sign-in cancelled.".into());
            }
            let profile = exchange(
                &self.client,
                &self.endpoints,
                &attempt,
                &issued,
                &code,
                self.store.as_ref(),
            )
            .await?;
            // Waits for any renewal of the old sign-in, so it cannot write over this one.
            let _renewal = self.refresh_lock.lock().await;
            {
                let pending = self
                    .pending
                    .lock()
                    .map_err(|_| "Sign-in state unavailable.")?;
                if cancelled.load(Ordering::Acquire) || pending.is_none() {
                    return Err("ChatGPT sign-in cancelled.".into());
                }
                self.sign_in_epoch.fetch_add(1, Ordering::AcqRel);
                save_profile(self.store.as_ref(), &profile)?;
                save_registration(self.store.as_ref(), &profile)?;
            }
            Ok(())
        }
        .await;
        if result.is_ok() {
            self.needs_reauth.store(false, Ordering::Release);
            self.damaged.store(false, Ordering::Release);
            self.set_refusal(None);
            if had_selection {
                // Same account (the exchange refuses another one): keep the model and
                // route, but drop what was fetched with the old tokens.
                self.catalog_cache.clear();
                self.revision.fetch_add(1, Ordering::AcqRel);
            } else {
                self.clear_selection();
            }
        }
        *self
            .pending
            .lock()
            .map_err(|_| "Sign-in state unavailable.")? = None;
        *self
            .error
            .lock()
            .map_err(|_| "Sign-in state unavailable.")? = result.err();
        self.status()
    }

    /// Signs out: the saved sign-in leaves this Mac first, and only then is its refresh token
    /// revoked at the provider. A sign-in that Keychain will not release (locked or denied)
    /// is left alone: it may be perfectly valid, and it could not be revoked unread.
    #[cfg(test)]
    async fn sign_out(&self) -> Result<Status, String> {
        let forgotten = self.forget_sign_in().await?;
        self.finish_sign_out(forgotten).await
    }

    /// Revokes what `forget_sign_in` left to revoke, and reports how that went.
    async fn finish_sign_out(&self, forgotten: Forgotten) -> Result<Status, String> {
        let warning = match forgotten {
            Forgotten::Revoke(revocation) => self.revoke(&revocation).await.err().map(|_| {
                "Signed out locally, but remote revocation was not confirmed. Disconnect Jargon in ChatGPT Settings → Apps."
            }),
            Forgotten::Done => None,
            Forgotten::Unread => Some(
                "Removed the saved sign-in from this Mac. It could not be read, so it was not revoked at ChatGPT. Disconnect Jargon in ChatGPT Settings → Apps.",
            ),
        };
        *self
            .error
            .lock()
            .map_err(|_| "Sign-in state unavailable.")? = warning.map(str::to_owned);
        self.status()
    }

    /// Deletes the saved sign-in from Keychain and says what is left to revoke. It waits for
    /// any renewal in flight, so it deletes (and revokes) the latest tokens, and bumps the
    /// sign-in epoch so nothing that began before it saves afterwards.
    async fn forget_sign_in(&self) -> Result<Forgotten, String> {
        self.cancel();
        self.store.forget_locks();
        let _renewal = self.refresh_lock.lock().await;
        let saved = read_profile(self.store.as_ref());
        if saved.as_ref().err() == Some(&ReadError::Locked) {
            return Err(ReadError::Locked.into());
        }
        if let Ok(mut selected) = self.selected_model.lock() {
            self.sign_in_epoch.fetch_add(1, Ordering::AcqRel);
            *selected = None;
        }
        self.clear_selection();
        self.needs_reauth.store(false, Ordering::Release);
        self.set_refusal(None);
        if let Ok(Some(profile)) = &saved {
            // Keeps the client and account so the next sign-in returns to them. Without it
            // the next sign-in only registers anew, so a failure here does not stop sign-out.
            save_registration(self.store.as_ref(), profile).ok();
        }
        self.store.delete("connection")?;
        self.damaged.store(false, Ordering::Release);
        self.abort_requests();
        Ok(match saved {
            Ok(Some(profile)) if !profile.refresh_token.is_empty() => {
                Forgotten::Revoke(Revocation {
                    client_id: profile.client_id.clone(),
                    refresh_token: Zeroizing::new(profile.refresh_token.clone()),
                })
            }
            Ok(_) => Forgotten::Done,
            Err(_) => Forgotten::Unread,
        })
    }

    async fn revoke(&self, revocation: &Revocation) -> Result<(), String> {
        let response = self
            .client
            .get(&self.endpoints.discovery)
            .send()
            .await
            .map_err(|_| "Discovery unavailable.")?;
        if !response.status().is_success() {
            return Err("Discovery unavailable.".into());
        }
        let document: Value =
            serde_json::from_slice(&bounded(response).await?).map_err(|_| "Discovery invalid.")?;
        if document["issuer"] != self.endpoints.issuer {
            return Err("Discovery issuer changed.".into());
        }
        let endpoint = document["revocation_endpoint"]
            .as_str()
            .ok_or("Revocation endpoint missing.")?;
        if !endpoint.starts_with(&format!("{}/", self.endpoints.issuer)) {
            return Err("Revocation endpoint invalid.".into());
        }
        let response = self
            .client
            .post(endpoint)
            .form(&[
                ("token", revocation.refresh_token.as_str()),
                ("token_type_hint", "refresh_token"),
                ("client_id", revocation.client_id.as_str()),
            ])
            .send()
            .await
            .map_err(|_| "Revocation unavailable.")?;
        if response.status() == reqwest::StatusCode::OK {
            Ok(())
        } else {
            Err("Revocation unconfirmed.".into())
        }
    }

    fn cancel(&self) {
        if let Ok(pending) = self.pending.lock() {
            if let Some(flag) = pending.as_ref() {
                flag.store(true, Ordering::Release);
            }
        }
    }
}

fn has_scope(scopes: &str, required: &str) -> bool {
    scopes
        .split_ascii_whitespace()
        .any(|scope| scope == required)
}

#[tauri::command]
pub async fn chatgpt_ipc(
    app: tauri::AppHandle,
    action: String,
    model: Option<String>,
) -> Result<Value, String> {
    use tauri::Manager;
    let state = app.state::<Arc<ChatgptState>>();
    let runtime = app.state::<crate::runtime::Runtime>();
    if action == "models" {
        return serde_json::to_value(state.models().await?)
            .map_err(|_| "Could not encode ChatGPT models.".into());
    }
    if action == "test" {
        return serde_json::to_value(inference::test_connection(&state).await?)
            .map_err(|_| "Could not encode the ChatGPT test.".into());
    }
    if action == "saved" {
        // Presence only: the tokens are not read, so launch never raises a Keychain prompt.
        return Ok(serde_json::json!({
            "saved": state.sign_in_saved(),
            "needsReauth": state.needs_reauth(),
        }));
    }
    let status = match action.as_str() {
        "status" => state.status()?,
        "retry" => state.retry()?,
        "connect" => state.sign_in().await?,
        "cancel" => {
            state.cancel();
            state.status()?
        }
        "select" => {
            let model = model.as_deref().ok_or("Choose a ChatGPT model.")?;
            runtime.select_chatgpt_model(&app, model).await?;
            state.status()?
        }
        // Like OpenRouter's Disconnect, sign-out never waits behind a dictation. The tokens
        // leave this Mac first (any in-flight request is stopped), then the route goes, and
        // only then is the provider asked to revoke them.
        "sign_out" => {
            let forgotten = state.forget_sign_in().await?;
            runtime.disconnect_chatgpt(&app)?;
            state.finish_sign_out(forgotten).await?
        }
        _ => return Err("Unknown ChatGPT action.".into()),
    };
    let mut value =
        serde_json::to_value(status).map_err(|_| "Could not encode ChatGPT status.".to_string())?;
    value["selected"] = Value::Bool(
        runtime.is_chatgpt() && value["phase"] == "connected" && value["planUsage"] == true,
    );
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[tokio::test]
    async fn initial_registration_is_bound_to_host_and_pkce() {
        let store = Memory::default();
        let attempt = Attempt::begin(&store, &Endpoints::default()).await.unwrap();
        let url = Url::parse(&attempt.authorization_url).unwrap();
        let params: HashMap<_, _> = url
            .query_pairs()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        assert_eq!(params["client_id"], "dynamic_agent_client");
        assert_eq!(params["agent_name_hint"], "Jargon");
        assert_eq!(params["scope"], SCOPES);
        assert_eq!(params["resource"], RESOURCE);
        assert!(params["ext_agent_host_id"].starts_with("urn:uuid:"));
        assert_eq!(
            params["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(attempt.verifier.as_bytes()))
        );
        assert_eq!(host_id(&store).unwrap(), params["ext_agent_host_id"]);
        assert!(attempt
            .callback(&format!("/auth/callback?code=abc&state={}", attempt.state))
            .is_err());
        assert!(attempt
            .callback("/auth/callback?code=abc&state=wrong&client_id=oaiapp_x")
            .is_err());
        assert!(attempt
            .callback(&format!(
                "/auth/callback?error=access_denied&state={}",
                attempt.state
            ))
            .is_err());
        assert_eq!(
            attempt
                .callback(&format!(
                    "/auth/callback?code=abc&state={}&client_id=oaiapp_x",
                    attempt.state
                ))
                .unwrap(),
            ("oaiapp_x".into(), "abc".into())
        );
    }

    #[tokio::test]
    async fn returning_registration_never_changes_client_or_subject() {
        let store = Memory::default();
        host_id(&store).unwrap();
        save_profile(
            &store,
            &Profile {
                host_id: host_id(&store).unwrap(),
                client_id: "oaiapp_original".into(),
                subject: "sub".into(),
                email: None,
                access_token: "token".into(),
                refresh_token: "refresh".into(),
                id_token: "id".into(),
                scopes: SCOPES.into(),
                expires_at: 100,
                scope_assumed: false,
            },
        )
        .unwrap();
        let attempt = Attempt::begin(&store, &Endpoints::default()).await.unwrap();
        assert!(!attempt.authorization_url.contains("agent_name_hint"));
        assert_eq!(attempt.previous_subject.as_deref(), Some("sub"));
        assert_eq!(
            attempt
                .callback(&format!("/auth/callback?code=abc&state={}", attempt.state))
                .unwrap()
                .0,
            "oaiapp_original"
        );
        assert!(attempt
            .callback(&format!(
                "/auth/callback?code=abc&state={}&client_id=oaiapp_other",
                attempt.state
            ))
            .is_err());
        assert!(!has_scope(
            "chatgpt.tokens.use.directly",
            "chatgpt.tokens.use.direct"
        ));
    }
}

#[cfg(test)]
mod http_tests {
    use super::*;

    async fn mock_reply(listener: TcpListener, bodies: Vec<String>) -> Vec<String> {
        let mut requests = Vec::new();
        for body in bodies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = vec![0u8; 8192];
            let mut size = socket.read(&mut request).await.unwrap();
            while let Some(headers_end) = request[..size]
                .windows(4)
                .position(|part| part == b"\r\n\r\n")
            {
                let header = String::from_utf8_lossy(&request[..headers_end]);
                let body_length = header
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if size >= headers_end + 4 + body_length {
                    break;
                }
                size += socket.read(&mut request[size..]).await.unwrap();
            }
            requests.push(String::from_utf8_lossy(&request[..size]).into_owned());
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
        requests
    }

    #[tokio::test]
    async fn browser_callback_with_crlf_headers_is_accepted() {
        let store = Memory::default();
        let attempt = Attempt::begin(&store, &Endpoints::default()).await.unwrap();
        let port = attempt.listener.local_addr().unwrap().port();
        let request = format!(
            "GET /auth/callback?state={}&code=abc&client_id=oaiapp_mock HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: test\r\n\r\n",
            attempt.state
        );
        let browser = tokio::spawn(async move {
            let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            socket.write_all(request.as_bytes()).await.unwrap();
            let mut reply = String::new();
            socket.read_to_string(&mut reply).await.unwrap();
            reply
        });
        let cancelled = AtomicBool::new(false);
        let outcome = tokio::time::timeout(Duration::from_secs(5), attempt.wait(&cancelled))
            .await
            .unwrap();
        assert_eq!(outcome.unwrap(), ("oaiapp_mock".into(), "abc".into()));
        let reply = browser.await.unwrap();
        assert!(reply.starts_with("HTTP/1.1 200 OK"));
        assert!(reply.ends_with("Return to Jargon to finish sign-in."));
    }

    #[tokio::test]
    async fn cancelled_loopback_wait_does_not_need_a_callback() {
        let store = Memory::default();
        let attempt = Attempt::begin(&store, &Endpoints::default()).await.unwrap();
        let cancelled = AtomicBool::new(true);
        let outcome = tokio::time::timeout(Duration::from_secs(1), attempt.wait(&cancelled))
            .await
            .unwrap();
        assert!(outcome.unwrap_err().contains("cancelled"));
    }

    #[tokio::test]
    async fn token_exchange_never_stores_unverified_credentials() {
        let store = Memory::default();
        let attempt = Attempt::begin(&store, &Endpoints::default()).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(mock_reply(listener, vec!["{\"access_token\":\"a\",\"refresh_token\":\"r\",\"id_token\":\"not-a-jwt\",\"scope\":\"chatgpt.tokens.use.direct\",\"token_type\":\"Bearer\",\"expires_in\":3600}".into(), "{\"keys\":[]}".into()]));
        let endpoints = Endpoints {
            token: format!("{endpoint}/token"),
            jwks: format!("{endpoint}/jwks"),
            ..Endpoints::default()
        };
        let client = Client::new();
        assert!(exchange(
            &client,
            &endpoints,
            &attempt,
            "oaiapp_mock",
            "mock-code",
            &store
        )
        .await
        .is_err());
        let requests = server.await.unwrap();
        let request = &requests[0];
        assert!(request.starts_with("POST /token HTTP/1.1"));
        assert!(request.contains("grant_type=authorization_code"));
        assert!(request.contains("client_id=oaiapp_mock"));
        assert!(request.contains("resource=https%3A%2F%2Fapi.openai.com%2Fv1"));
        assert!(requests[1].starts_with("GET /jwks HTTP/1.1"));
        assert!(store.load("connection").unwrap().is_none());
    }

    #[tokio::test]
    async fn revocation_uses_discovery_and_refresh_token_form() {
        let store = Arc::new(Memory::default());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let issuer = base.clone();
        let discovery =
            format!("{{\"issuer\":\"{issuer}\",\"revocation_endpoint\":\"{issuer}/revoke\"}}");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for reply in [discovery, String::new()] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0u8; 8192];
                let count = socket.read(&mut bytes).await.unwrap();
                requests.push(String::from_utf8_lossy(&bytes[..count]).into_owned());
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await.unwrap();
            }
            requests
        });
        let endpoints = Endpoints {
            issuer: base.clone(),
            discovery: format!("{base}/.well-known/openid-configuration"),
            ..Endpoints::default()
        };
        let state = ChatgptState {
            store,
            endpoints,
            client: Client::new(),
            pending: Mutex::new(None),
            error: Mutex::new(None),
            selected_model: Mutex::new(None),
            revision: std::sync::atomic::AtomicU32::new(1),
            ..ChatgptState::default()
        };
        state
            .revoke(&Revocation {
                client_id: "oaiapp_mock".into(),
                refresh_token: Zeroizing::new("refresh-secret".into()),
            })
            .await
            .unwrap();
        let requests = server.await.unwrap();
        assert!(requests[0].starts_with("GET /.well-known/openid-configuration"));
        assert!(requests[1].starts_with("POST /revoke"));
        assert!(requests[1].contains("token=refresh-secret"));
        assert!(requests[1].contains("token_type_hint=refresh_token"));
        assert!(requests[1].contains("client_id=oaiapp_mock"));
    }

    fn saved_profile(store: &Memory) {
        save_profile(
            store,
            &Profile {
                host_id: "urn:uuid:5f0c6d1e-7c1a-4a8e-9a43-0b1f5d1f2a10".into(),
                client_id: "oaiapp_mock".into(),
                subject: "subject".into(),
                email: Some("person@example.com".into()),
                access_token: "access".into(),
                refresh_token: "refresh-secret".into(),
                id_token: "id".into(),
                scopes: SCOPES.into(),
                expires_at: u64::MAX,
                scope_assumed: false,
            },
        )
        .unwrap();
    }

    /// A state whose provider endpoints point at `base`; nothing reaches the real issuer.
    fn state_at(store: Arc<Memory>, base: &str) -> ChatgptState {
        ChatgptState {
            store,
            endpoints: Endpoints {
                issuer: base.into(),
                discovery: format!("{base}/.well-known/openid-configuration"),
                ..Endpoints::default()
            },
            ..ChatgptState::default()
        }
    }

    /// A damaged saved sign-in is shown as such instead of failing the pane, a new sign-in
    /// can start over it, and signing out removes it without trying to revoke it.
    #[tokio::test]
    async fn a_damaged_saved_sign_in_can_be_replaced_or_removed() {
        let store = Arc::new(Memory::default());
        store.save("connection", b"{not a profile").unwrap();
        store.save("host", b"not-a-host-id").unwrap();
        let state = state_at(store.clone(), "http://127.0.0.1:9");
        assert!(state.sign_in_saved(), "not yet read in this run");
        let status = state.status().unwrap();
        assert_eq!(status.phase, "disconnected");
        assert_eq!(status.saved_state, SavedState::Damaged);
        assert_eq!(
            status.error, None,
            "the item's state is not an error message"
        );
        assert!(
            !state.sign_in_saved(),
            "once found damaged it is not reported as ready"
        );
        // A failed sign-in attempt's reason stays visible over the damaged item.
        *state.error.lock().unwrap() = Some("sign-in failed".into());
        let status = state.status().unwrap();
        assert_eq!(status.error.as_deref(), Some("sign-in failed"));
        assert_eq!(status.saved_state, SavedState::Damaged);
        *state.error.lock().unwrap() = None;

        let attempt = Attempt::begin(store.as_ref(), &state.endpoints)
            .await
            .unwrap();
        assert!(attempt.authorization_url.contains("agent_name_hint=Jargon"));
        let host = host_id(store.as_ref()).unwrap();
        assert!(host.starts_with("urn:uuid:"), "a new host ID replaced it");
        drop(attempt);

        let status = state.sign_out().await.unwrap();
        assert!(store.load("connection").unwrap().is_none());
        assert_eq!(status.saved_state, SavedState::Ok);
        assert_eq!(status.phase, "disconnected");
        assert!(status.error.is_some(), "says it could not be revoked");
    }

    /// A locked Keychain (or denied access) says nothing about the sign-in itself, so it is
    /// never deleted unread and unrevoked: sign-out refuses until Keychain releases it.
    #[tokio::test]
    async fn a_locked_keychain_never_deletes_the_saved_sign_in() {
        let store = Arc::new(Memory::default());
        saved_profile(&store);
        store.locked.store(true, Ordering::Release);
        let state = state_at(store.clone(), "http://127.0.0.1:9");
        let status = state.status().unwrap();
        assert_eq!(status.saved_state, SavedState::Locked);
        assert!(state.sign_in_saved(), "locked is not damaged");
        assert_eq!(
            Attempt::begin(store.as_ref(), &state.endpoints).await.err(),
            Some(String::from(ReadError::Locked))
        );
        assert_eq!(
            state.sign_out().await.err(),
            Some(String::from(ReadError::Locked))
        );
        store.locked.store(false, Ordering::Release);
        assert!(store.load("connection").unwrap().is_some(), "still saved");
        assert_eq!(state.retry().unwrap().saved_state, SavedState::Ok);
    }

    /// The pane polls the status every second; a locked read is asked once, not on every
    /// poll, until the user tries again.
    #[test]
    fn a_locked_read_is_not_repeated_until_the_user_tries_again() {
        let memory = Arc::new(Memory::default());
        saved_profile(&memory);
        memory.locked.store(true, Ordering::Release);
        let state = ChatgptState {
            store: Arc::new(RememberLocked::new(memory.clone())),
            ..ChatgptState::default()
        };
        for _ in 0..3 {
            assert_eq!(state.status().unwrap().saved_state, SavedState::Locked);
        }
        assert_eq!(memory.loads.load(Ordering::Acquire), 1);
        memory.locked.store(false, Ordering::Release);
        assert_eq!(state.status().unwrap().saved_state, SavedState::Locked);
        assert_eq!(memory.loads.load(Ordering::Acquire), 1, "still remembered");
        assert_eq!(state.retry().unwrap().saved_state, SavedState::Ok);
        assert_eq!(memory.loads.load(Ordering::Acquire), 2);
    }

    /// A model checked against one sign-in is never selected after a sign-out (or a new
    /// sign-in) lands in between.
    #[tokio::test]
    async fn a_model_checked_before_a_sign_out_is_not_selected_after_it() {
        let store = Arc::new(Memory::default());
        saved_profile(&store);
        let state = state_at(store.clone(), "http://127.0.0.1:9");
        let checked = OfferedModel {
            slug: "good".into(),
            epoch: state.epoch(),
        };
        state.forget_sign_in().await.unwrap();
        assert!(state.set_model(checked).is_err());
        assert!(state.model().is_err(), "no selection left behind");

        saved_profile(&store);
        let stale = OfferedModel {
            slug: "good".into(),
            epoch: state.epoch() - 1,
        };
        assert!(state.set_model(stale).is_err());
        let current = OfferedModel {
            slug: "good".into(),
            epoch: state.epoch(),
        };
        state.set_model(current).unwrap();
        assert_eq!(state.model().unwrap(), "good");
    }

    /// Sign-out removes the tokens from this Mac before it asks the provider to revoke them,
    /// so a slow or failed revocation never leaves them behind.
    #[tokio::test]
    async fn sign_out_forgets_the_tokens_before_revoking_them() {
        let store = Arc::new(Memory::default());
        saved_profile(&store);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let discovery =
            format!("{{\"issuer\":\"{base}\",\"revocation_endpoint\":\"{base}/revoke\"}}");
        let observed = store.clone();
        let server = tokio::spawn(async move {
            let mut saved_while_revoking = Vec::new();
            for reply in [discovery, String::new()] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = vec![0u8; 8192];
                assert!(socket.read(&mut bytes).await.unwrap() > 0);
                saved_while_revoking.push(observed.load("connection").unwrap().is_some());
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).as_bytes()).await.unwrap();
            }
            saved_while_revoking
        });
        let state = state_at(store.clone(), &base);
        let status = state.sign_out().await.unwrap();
        assert_eq!(server.await.unwrap(), vec![false, false]);
        assert_eq!(status.error, None, "revocation confirmed");
        assert!(store.load("registration").unwrap().is_some());
    }

    /// A signing key made for this test run only; nothing is stored.
    fn signing_key() -> ring::signature::RsaKeyPair {
        let generated = std::process::Command::new("openssl")
            .args([
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
                "-outform",
                "DER",
            ])
            .output()
            .expect("openssl generates the test key");
        assert!(generated.status.success());
        // OpenSSL writes PKCS #8; the LibreSSL that macOS ships writes a bare RSAPrivateKey.
        ring::signature::RsaKeyPair::from_pkcs8(&generated.stdout)
            .or_else(|_| ring::signature::RsaKeyPair::from_der(&generated.stdout))
            .unwrap()
    }

    fn jwks(key: &ring::signature::RsaKeyPair) -> String {
        let public = ring::rsa::PublicKeyComponents::<Vec<u8>>::from(key.public());
        serde_json::json!({"keys": [{
            "kid": "test-key",
            "kty": "RSA",
            "use": "sig",
            "n": URL_SAFE_NO_PAD.encode(&public.n),
            "e": URL_SAFE_NO_PAD.encode(&public.e),
        }]})
        .to_string()
    }

    fn id_token(key: &ring::signature::RsaKeyPair, issuer: &str, nonce: &str) -> String {
        let encode = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let signed = format!(
            "{}.{}",
            encode(serde_json::json!({"alg": "RS256", "typ": "JWT", "kid": "test-key"})),
            encode(serde_json::json!({
                "iss": issuer,
                "aud": "oaiapp_mock",
                "sub": "subject",
                "nonce": nonce,
                "exp": now().unwrap() + 600,
            })),
        );
        let mut signature = vec![0; key.public().modulus_len()];
        key.sign(
            &ring::signature::RSA_PKCS1_SHA256,
            &ring::rand::SystemRandom::new(),
            signed.as_bytes(),
            &mut signature,
        )
        .unwrap();
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    /// Runs a token exchange against a local issuer whose reply carries `scope`.
    async fn exchange_with_scope(scope: Option<&str>) -> (Result<Profile, String>, Memory) {
        let store = Memory::default();
        let attempt = Attempt::begin(&store, &Endpoints::default()).await.unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let key = signing_key();
        let mut reply = serde_json::json!({
            "access_token": "a",
            "refresh_token": "r",
            "id_token": id_token(&key, &base, &attempt.nonce),
            "token_type": "Bearer",
            "expires_in": 3600,
        });
        if let Some(scope) = scope {
            reply["scope"] = scope.into();
        }
        let server = tokio::spawn(mock_reply(listener, vec![reply.to_string(), jwks(&key)]));
        let endpoints = Endpoints {
            issuer: base.clone(),
            token: format!("{base}/token"),
            jwks: format!("{base}/jwks"),
            ..Endpoints::default()
        };
        let exchanged = exchange(
            &Client::new(),
            &endpoints,
            &attempt,
            "oaiapp_mock",
            "mock-code",
            &store,
        )
        .await;
        server.await.unwrap();
        (exchanged, store)
    }

    /// RFC 6749 §5.1: a reply without `scope` granted what was asked for. The sign-in is
    /// accepted and remembers that its scope was assumed.
    #[tokio::test]
    async fn a_token_reply_without_scope_is_accepted_as_assumed() {
        let (exchanged, _) = exchange_with_scope(None).await;
        let profile = exchanged.unwrap();
        assert_eq!(profile.scopes, SCOPES);
        assert!(profile.scope_assumed);
        let (exchanged, _) = exchange_with_scope(Some("openid chatgpt.tokens.use.direct")).await;
        assert!(!exchanged.unwrap().scope_assumed);
    }

    /// A stated scope without plan use is refused, and nothing is stored.
    #[tokio::test]
    async fn a_token_reply_whose_scope_lacks_plan_use_is_refused() {
        let (exchanged, store) = exchange_with_scope(Some("openid profile email")).await;
        assert!(exchanged.is_err());
        assert!(store.load("connection").unwrap().is_none());
    }

    #[test]
    fn a_saved_sign_in_from_before_scope_assumed_still_reads() {
        let store = Memory::default();
        saved_profile(&store);
        let mut value: Value =
            serde_json::from_slice(&store.load("connection").unwrap().unwrap()).unwrap();
        value.as_object_mut().unwrap().remove("scope_assumed");
        store
            .save("connection", value.to_string().as_bytes())
            .unwrap();
        assert!(!read_profile(&store).unwrap().unwrap().scope_assumed);
    }
}

/// Test-only: records what the model catalog said about a model's image input.
#[cfg(test)]
impl ChatgptState {
    pub(crate) fn mark_image_input_for_test(&self, model: &str, supported: bool) {
        self.image_models
            .lock()
            .unwrap()
            .insert(model.to_owned(), supported);
    }
}

/// Test-only: a state with an in-memory credential store holding a plan-scoped
/// profile and a selected model, so route code that needs `connection()` can be
/// exercised without the Keychain or the network.
#[cfg(test)]
pub(crate) fn connected_state_for_test(model: &str) -> ChatgptState {
    let store = Memory::default();
    save_profile(
        &store,
        &Profile {
            host_id: "urn:uuid:test".into(),
            client_id: "oaiapp_test".into(),
            subject: "subject".into(),
            email: None,
            access_token: "synthetic-access".into(),
            refresh_token: "synthetic-refresh".into(),
            id_token: "synthetic-id".into(),
            scopes: "chatgpt.tokens.use.direct".into(),
            expires_at: u64::MAX,
            scope_assumed: false,
        },
    )
    .unwrap();
    let state = ChatgptState {
        store: Arc::new(store),
        ..ChatgptState::default()
    };
    *state.selected_model.lock().unwrap() = Some(model.into());
    state
}

/// Test-only: an in-memory credential store. While `locked` is set every read is refused,
/// as Keychain does when it is locked or access was denied; writes and deletes still work.
/// `loads` counts the reads that reached it.
#[cfg(test)]
#[derive(Default)]
struct Memory {
    items: Mutex<std::collections::HashMap<String, Vec<u8>>>,
    locked: AtomicBool,
    loads: std::sync::atomic::AtomicUsize,
}

#[cfg(test)]
impl Store for Arc<Memory> {
    fn load(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, ReadError> {
        self.as_ref().load(account)
    }
    fn save(&self, account: &str, bytes: &[u8]) -> Result<(), String> {
        self.as_ref().save(account, bytes)
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.as_ref().delete(account)
    }
    fn exists(&self, account: &str) -> Result<bool, ReadError> {
        self.as_ref().exists(account)
    }
}

#[cfg(test)]
impl Store for Memory {
    fn load(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, ReadError> {
        self.loads.fetch_add(1, Ordering::AcqRel);
        if self.locked.load(Ordering::Acquire) {
            return Err(ReadError::Locked);
        }
        Ok(self
            .items
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .map(Zeroizing::new))
    }
    fn save(&self, account: &str, bytes: &[u8]) -> Result<(), String> {
        self.items
            .lock()
            .unwrap()
            .insert(account.into(), bytes.into());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        self.items.lock().unwrap().remove(account);
        Ok(())
    }
    /// Like the Keychain's attributes-only search: answers even while reads are refused.
    fn exists(&self, account: &str) -> Result<bool, ReadError> {
        Ok(self.items.lock().unwrap().contains_key(account))
    }
}
