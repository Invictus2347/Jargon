//! Test stand-ins shared by every route's tests: Keychain stores and loopback HTTP servers.
//! Other crates reach only [`openrouter_in_memory`], through the `test-support` feature.
#![cfg_attr(not(test), allow(dead_code))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a stand-in that cannot be set up fails the test that asked for it"
)]
use crate::{
    credentials::CredentialStore, transport::Http, ApiKey, Error, ErrorCode, OpenAi,
    OpenRouterProfile, Profile, Protocol, Result, Service,
};
use serde_json::Value;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

/// An in-memory Keychain that counts its calls and can deny each one, or hold `load` and
/// `set` long enough for a test to act while they run.
#[derive(Default)]
pub(crate) struct MemoryKeys {
    pub(crate) key: Mutex<Option<String>>,
    pub(crate) loads: AtomicUsize,
    pub(crate) sets: AtomicUsize,
    pub(crate) deletes: AtomicUsize,
    pub(crate) deny_delete: Mutex<bool>,
    pub(crate) deny_set: Mutex<bool>,
    pub(crate) deny_load: Mutex<bool>,
    pub(crate) delay: AtomicBool,
    pub(crate) entered: AtomicBool,
}
impl MemoryKeys {
    fn denied(flag: &Mutex<bool>) -> Result<()> {
        if *flag.lock().unwrap() {
            return Err(Error::before(ErrorCode::KeychainLockedOrDenied));
        }
        Ok(())
    }
    /// Stands in for a Keychain prompt the user has not answered yet.
    fn hold(&self) {
        if self.delay.load(Ordering::Acquire) {
            self.entered.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(150));
        }
    }
}
impl CredentialStore for MemoryKeys {
    fn load(&self, _: &str) -> Result<Option<ApiKey>> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        Self::denied(&self.deny_load)?;
        self.hold();
        self.key
            .lock()
            .unwrap()
            .clone()
            .map(ApiKey::new)
            .transpose()
    }
    fn set(&self, _: &str, key: &ApiKey) -> Result<()> {
        self.sets.fetch_add(1, Ordering::SeqCst);
        Self::denied(&self.deny_set)?;
        self.hold();
        *self.key.lock().unwrap() = Some(key.0.to_string());
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<()> {
        self.deletes.fetch_add(1, Ordering::SeqCst);
        Self::denied(&self.deny_delete)?;
        *self.key.lock().unwrap() = None;
        Ok(())
    }
}

/// Stands in for the Keychain across an app relaunch. `load` is the only call that can raise
/// a Keychain access prompt, so it is counted; `exists` answers from the item alone.
pub(crate) struct SavedKeys {
    pub(crate) key: Mutex<Option<String>>,
    pub(crate) loads: AtomicUsize,
}
impl SavedKeys {
    pub(crate) fn holding(key: &str) -> Self {
        Self {
            key: Mutex::new(Some(key.into())),
            loads: AtomicUsize::new(0),
        }
    }
}
impl CredentialStore for SavedKeys {
    fn load(&self, _: &str) -> Result<Option<ApiKey>> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.key
            .lock()
            .unwrap()
            .clone()
            .map(ApiKey::new)
            .transpose()
    }
    fn set(&self, _: &str, key: &ApiKey) -> Result<()> {
        *self.key.lock().unwrap() = Some(key.0.to_string());
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<()> {
        *self.key.lock().unwrap() = None;
        Ok(())
    }
    fn exists(&self, _: &str) -> Result<bool> {
        Ok(self.key.lock().unwrap().is_some())
    }
}

/// Each request's head and body, in arrival order.
pub(crate) type CapturedRequests = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// A loopback server answering every request with one fixed reply. Stops when dropped.
pub(crate) struct Server {
    pub(crate) url: String,
    pub(crate) requests: CapturedRequests,
    arrived: Arc<tokio::sync::watch::Sender<usize>>,
    task: tokio::task::JoinHandle<()>,
}
impl Server {
    /// The requests recorded once at least `count` have arrived.
    pub(crate) async fn received(&self, count: usize) -> Vec<(String, Vec<u8>)> {
        let mut arrived = self.arrived.subscribe();
        tokio::time::timeout(Duration::from_secs(5), arrived.wait_for(|n| *n >= count))
            .await
            .expect("the requests arrive")
            .expect("the server is running");
        self.requests.lock().unwrap().clone()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Reads one request from `socket`: its head, and its body when it declares one. `None` once
/// the client closed the connection.
async fn read_request(socket: &mut TcpStream, buffered: &mut Vec<u8>) -> Option<(String, Vec<u8>)> {
    let mut chunk = [0; 4096];
    let end = loop {
        if let Some(end) = buffered.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            break end;
        }
        let count = socket.read(&mut chunk).await.unwrap_or(0);
        if count == 0 {
            return None;
        }
        buffered.extend_from_slice(&chunk[..count]);
    };
    let head = String::from_utf8_lossy(&buffered[..end]).to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    while buffered.len() < end + 4 + length {
        let count = socket.read(&mut chunk).await.unwrap_or(0);
        if count == 0 {
            return None;
        }
        buffered.extend_from_slice(&chunk[..count]);
    }
    let body = buffered[end + 4..end + 4 + length].to_vec();
    buffered.drain(..end + 4 + length);
    Some((head, body))
}

/// Serves `path` on loopback: records each request, waits `delay`, then replies `status`
/// with `body`, and a redirect `Location` when `redirect` is set (a client must not follow it).
pub(crate) async fn serve(
    path: &str,
    status: u16,
    body: Value,
    delay: Duration,
    redirect: bool,
) -> Server {
    let location = if redirect {
        "Location: https://example.invalid/stolen\r\n"
    } else {
        ""
    };
    serve_with(path, delay, location, move |_| (status, body.clone())).await
}

/// Serves `path` on loopback, answering each request with what `reply` returns for its head.
pub(crate) async fn serve_with(
    path: &str,
    delay: Duration,
    extra_headers: &'static str,
    reply: impl Fn(&str) -> (u16, Value) + Send + Sync + 'static,
) -> Server {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{path}", listener.local_addr().unwrap());
    let requests: CapturedRequests = Arc::default();
    let arrived = Arc::new(tokio::sync::watch::Sender::new(0));
    let (sink, count, reply) = (requests.clone(), arrived.clone(), Arc::new(reply));
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (sink, count, reply) = (sink.clone(), count.clone(), reply.clone());
            tokio::spawn(async move {
                let Some((head, body)) = read_request(&mut socket, &mut Vec::new()).await else {
                    return;
                };
                let (status, answer) = reply(&head);
                sink.lock().unwrap().push((head, body));
                count.send_modify(|count| *count += 1);
                tokio::time::sleep(delay).await;
                let answer = serde_json::to_vec(&answer).unwrap();
                let head = format!(
                    "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\n{extra_headers}Connection: close\r\n\r\n",
                    answer.len()
                );
                // The client may have hung up (a cancelled request); nothing is left to tell.
                if socket.write_all(head.as_bytes()).await.is_ok() {
                    socket.write_all(&answer).await.ok();
                }
            });
        }
    });
    Server {
        url,
        requests,
        arrived,
        task,
    }
}

/// A keep-alive loopback server that answers `{}` to every request on a connection.
pub(crate) struct KeepAlive {
    pub(crate) url: String,
    /// Connections accepted.
    pub(crate) accepted: Arc<AtomicUsize>,
    /// Each request's method, in arrival order.
    pub(crate) methods: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for KeepAlive {
    fn drop(&mut self) {
        self.task.abort();
    }
}
pub(crate) async fn keep_alive(path: &str) -> KeepAlive {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}{path}", listener.local_addr().unwrap());
    let accepted = Arc::new(AtomicUsize::new(0));
    let methods = Arc::new(Mutex::new(vec![]));
    let (count, seen) = (accepted.clone(), methods.clone());
    let task = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buffered = Vec::new();
                while let Some((head, _)) = read_request(&mut socket, &mut buffered).await {
                    let method = head.split(' ').next().unwrap().to_string();
                    let head_only = method == "HEAD";
                    seen.lock().unwrap().push(method);
                    let head =
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n";
                    if socket.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    if !head_only && socket.write_all(b"{}").await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    KeepAlive {
        url,
        accepted,
        methods,
        task,
    }
}

/// Test connections over `keys` and a loopback `http`.
#[cfg(test)]
impl Service<OpenAi> {
    pub(crate) fn create(
        profile: Profile,
        keys: Arc<dyn CredentialStore>,
        http: Http,
    ) -> Result<Self> {
        Self::create_with_protocol(profile, keys, http, OpenAi::Direct)
    }
    pub(crate) fn create_with_protocol(
        profile: Profile,
        keys: Arc<dyn CredentialStore>,
        http: Http,
        protocol: OpenAi,
    ) -> Result<Self> {
        Self::build(
            profile.profile_id,
            profile.revision,
            protocol,
            (),
            keys,
            http,
        )
    }
}
#[cfg(test)]
impl Service<crate::anthropic::Anthropic> {
    pub(crate) fn create(
        profile: crate::anthropic::Profile,
        keys: Arc<dyn CredentialStore>,
        http: Http,
    ) -> Result<Self> {
        let (profile_id, revision, picked) = Self::picked(profile)?;
        Self::build(profile_id, revision, Self::protocol(), picked, keys, http)
    }
}

/// An OpenRouter connection whose key is kept in memory instead of the Keychain.
pub fn openrouter_in_memory(profile: Profile, route: OpenRouterProfile) -> Result<Service<OpenAi>> {
    route.validate()?;
    let protocol = OpenAi::OpenRouter;
    let http = Http::new(
        format!("{}{}", protocol.origin(), protocol.path()),
        Duration::from_secs(30),
    )?;
    Service::build(
        profile.profile_id,
        profile.revision,
        protocol,
        (),
        Arc::new(MemoryKeys::default()),
        http,
    )
}
