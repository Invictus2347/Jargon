use super::*;
use std::os::unix::fs::PermissionsExt;
use std::{fs, io::Write, path::Path, sync::Arc, time::Duration};
use tokio::time::Instant;
fn canonical_temp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("jargon-test-")
        .tempdir_in("/private/tmp")
        .unwrap()
}
#[test]
fn service_and_load_future_are_send() {
    fn assert_sync<T: Send + Sync>() {}
    assert_sync::<BundledRewriteService>();
    let d = canonical_temp();
    let service = BundledRewriteService::new(d.path(), SharedInferenceGate::new()).unwrap();
    fn assert_send<T: Send>(_: T) {}
    assert_send(service.load(CancellationToken::new()));
    let cancel = CancellationToken::new();
    assert_send(service.install_download(SMALL_ID, &cancel, |_| {}));
}
#[test]
fn exclusive_heavy_gate_rejects_overlap_without_waiting() {
    let gate = SharedInferenceGate::new();
    let asr = gate.try_acquire(HeavyKind::Asr).unwrap();
    assert!(matches!(
        gate.try_acquire(HeavyKind::Compose),
        Err(Error::HeavyInferenceBusy)
    ));
    drop(asr);
    let compose = gate.try_acquire(HeavyKind::Compose).unwrap();
    assert_eq!(gate.active().unwrap(), Some(HeavyKind::Compose));
    assert!(matches!(
        gate.try_acquire(HeavyKind::Asr),
        Err(Error::HeavyInferenceBusy)
    ));
    drop(compose);
    assert_eq!(gate.active().unwrap(), None);
}
#[test]
fn root_lock_interrupted_staging_and_selection_recovery() {
    let d = canonical_temp();
    let s = BundledRewriteService::new(d.path(), SharedInferenceGate::new()).unwrap();
    assert!(matches!(
        BundledRewriteService::new(d.path(), SharedInferenceGate::new()),
        Err(Error::Busy)
    ));
    assert!(s.select("../../escape").is_err());
    assert!(matches!(s.select(SMALL_ID), Err(Error::NotInstalled)));
    fs::write(d.path().join("staging/partial"), b"partial").unwrap();
    drop(s);
    fs::write(d.path().join("selection.json"), b"broken").unwrap();
    let s = BundledRewriteService::new(d.path(), SharedInferenceGate::new()).unwrap();
    assert!(!d.path().join("staging/partial").exists());
    assert!(s.snapshot().unwrap().selection_error.is_some());
    assert!(s.snapshot().unwrap().selected_model_id.is_none());
}
#[tokio::test]
async fn imports_reject_wrong_size_and_cancel_without_activation() {
    let d = canonical_temp();
    let s = BundledRewriteService::new(d.path(), SharedInferenceGate::new()).unwrap();
    let wrong = d.path().join("bad");
    fs::write(&wrong, b"bad").unwrap();
    assert!(matches!(
        s.import_files(SMALL_ID, &wrong, &wrong, &CancellationToken::new(), |_| {})
            .await,
        Err(Error::Integrity)
    ));
    assert!(!d.path().join(SMALL_ID).exists());
    assert_eq!(fs::read_dir(d.path().join("staging")).unwrap().count(), 0);
    let c = CancellationToken::new();
    c.cancel();
    assert!(matches!(
        s.import_files(SMALL_ID, &wrong, &wrong, &c, |_| {}).await,
        Err(Error::Cancelled)
    ));
}
#[tokio::test]
async fn hash_detects_same_size_corruption_and_copy_is_bounded() {
    let d = canonical_temp();
    let input = d.path().join("in");
    fs::write(&input, b"abc").unwrap();
    let c = CancellationToken::new();
    assert_eq!(
        install::hash(&input, &c).await.unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    fs::write(&input, b"abd").unwrap();
    assert_ne!(
        install::hash(&input, &c).await.unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(matches!(
        install::copy(&input, &d.path().join("out"), 4, &c, &|_| {}).await,
        Err(Error::Integrity)
    ));
}
#[test]
fn symlink_storage_and_unexpected_archive_entries_are_rejected() {
    let d = canonical_temp();
    let link = d.path().join("link");
    std::os::unix::fs::symlink(d.path(), &link).unwrap();
    assert!(matches!(
        BundledRewriteService::new(&link, SharedInferenceGate::new()),
        Err(Error::UnsafePath)
    ));
    for name in [
        "../escape",
        "llama-b11046/surprise",
        "llama-b11046/../../escape",
    ] {
        let archive = d.path().join("bad.tar.gz");
        let out = fs::File::create(&archive).unwrap();
        let gzip = flate2::write::GzEncoder::new(out, flate2::Compression::fast());
        let mut tar = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_size(0);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o700);
        header.set_cksum();
        tar.append(&header, &b""[..]).unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let target = d.path().join(format!("extract-{}", uuid::Uuid::new_v4()));
        assert!(matches!(
            install::extract(&archive, &target, &CancellationToken::new()),
            Err(Error::UnsafePath)
        ));
    }
}
#[test]
fn catalog_is_pinned_license_eligible_and_below_download_target() {
    // Only licenses whose full text ships beside the weights are eligible.
    let mut ids = std::collections::HashSet::new();
    let mut urls = std::collections::HashSet::new();
    assert_eq!(CATALOG.iter().filter(|p| p.recommended).count(), 1);
    for p in CATALOG {
        assert!(matches!(p.license, "Apache-2.0" | "MIT"));
        assert!(ids.insert(p.id) && urls.insert(p.download_url));
        assert!(p.download_url.starts_with("https://huggingface.co/"));
        assert!(p.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(p.speed_score <= 100 && p.quality_score <= 100);
        assert!(p.download_bytes < 6 * 1024 * 1024 * 1024);
        assert_eq!(p.sha256.len(), 64);
        assert!(p.download_url.contains(p.source_revision));
        assert_eq!(p.context_tokens, 8192);
        assert!(p.output_tokens <= 2048);
    }
    let files = catalog::runtime_files();
    assert!(files
        .iter()
        .any(|f| f.name == "llama-server" && f.sha256.is_some()));
}
#[tokio::test]
async fn deadline_and_cancel_interrupt_hanging_work() {
    let cancel = CancellationToken::new();
    assert_eq!(
        run(
            &cancel,
            Instant::now() + Duration::from_millis(15),
            std::future::pending::<Result<()>>()
        )
        .await,
        Err(Error::Timeout)
    );
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(15)).await;
        c.cancel()
    });
    let start = Instant::now();
    assert_eq!(
        run(
            &cancel,
            Instant::now() + Duration::from_secs(5),
            std::future::pending::<Result<()>>()
        )
        .await,
        Err(Error::Cancelled)
    );
    assert!(start.elapsed() < Duration::from_secs(1));
}
fn executable(dir: &Path, body: &str) -> std::path::PathBuf {
    let p = dir.join(format!("worker-{}", uuid::Uuid::new_v4()));
    let mut f = fs::File::create(&p).unwrap();
    f.write_all(body.as_bytes()).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
    p
}
#[tokio::test]
async fn hang_and_crash_children_are_owned_and_cancelled_under_one_second() {
    let d = canonical_temp();
    let exe = executable(d.path(), "#!/bin/sh\nexec /bin/sleep 60\n");
    let launch = worker::Launch {
        model_id: SMALL_ID.into(),
        model_root: d.path().into(),
        socket: d.path().join("model.sock"),
    };
    let child = worker::ManagedChild::spawn(&exe, &launch).unwrap();
    assert!(!child.poll().unwrap());
    let start = Instant::now();
    drop(child);
    assert!(start.elapsed() < Duration::from_secs(1));
    let crash = executable(d.path(), "#!/bin/sh\nexit 9\n");
    let result = worker::ManagedChild::spawn(&crash, &launch);
    if let Ok(child) = result {
        let deadline = Instant::now() + Duration::from_millis(750);
        loop {
            if matches!(child.poll(), Err(Error::ChildCrashed)) {
                break;
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
#[test]
fn bundled_without_selection_never_starts_worker() {
    let d = canonical_temp();
    let service =
        Arc::new(BundledRewriteService::new(d.path(), SharedInferenceGate::new()).unwrap());
    assert!(matches!(service.connection(), Err(Error::NotInstalled)));
    assert!(service.snapshot().unwrap().loaded_model_id.is_none());
}

#[test]
fn critical_pressure_and_either_combined_peak_limit_fail_closed() {
    assert_eq!(worker::resource_admission(2, 1, 1), Ok(()));
    assert_eq!(
        worker::resource_admission(4, 1, 1),
        Err(Error::MemoryPressure)
    );
    assert_eq!(
        worker::resource_admission(1, worker::MAX_COMBINED_BYTES + 1, 1),
        Err(Error::MemoryPressure)
    );
    assert_eq!(
        worker::resource_admission(1, 1, worker::MAX_COMBINED_BYTES + 1),
        Err(Error::MemoryPressure)
    );
    assert_eq!(
        worker::resource_admission(1, worker::MAX_COMBINED_BYTES, 1),
        Ok(())
    );
}

#[test]
fn actual_sandbox_allows_private_unix_listener_and_denies_ip() {
    let d = canonical_temp();
    let socket = d.path().join("model.sock");
    let script=format!("import socket\ns=socket.socket(socket.AF_UNIX)\ns.bind({:?})\ns.listen()\ntry:\n socket.socket().connect(('127.0.0.1',9))\n raise RuntimeError('IP unexpectedly allowed')\nexcept PermissionError:\n print('unix_listener_ok_ip_denied')",socket.to_str().unwrap());
    let out = std::process::Command::new("/usr/bin/sandbox-exec")
        .args([
            "-p",
            &worker::sandbox_profile(socket.to_str().unwrap()),
            "/usr/bin/python3",
            "-c",
            &script,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "unix_listener_ok_ip_denied"
    );
}

#[test]
fn recorded_integrity_failure_survives_restart_until_remove() {
    let dir = canonical_temp();
    let service = BundledRewriteService::new(dir.path(), SharedInferenceGate::new()).unwrap();
    let model = dir.path().join(SMALL_ID);
    fs::create_dir(&model).unwrap();
    install::atomic(&model, "integrity-failed", b"reinstall_required").unwrap();
    assert_eq!(
        install::validate(&model, CATALOG.iter().find(|p| p.id == SMALL_ID).unwrap()),
        Err(Error::Integrity)
    );
    drop(service);
    let service = BundledRewriteService::new(dir.path(), SharedInferenceGate::new()).unwrap();
    let snapshot = service.snapshot().unwrap();
    let status = snapshot.models.iter().find(|m| m.id == SMALL_ID).unwrap();
    assert!(status.installed);
    assert!(!status.verified);
    assert!(status.error.as_ref().unwrap().contains("Integrity"));
    service.remove(SMALL_ID).unwrap();
    assert!(!model.exists());
}

#[test]
fn integrity_marker_refuses_symlinked_model_root_without_any_write() {
    let dir = canonical_temp();
    let outside = canonical_temp();
    let link = dir.path().join(SMALL_ID);
    std::os::unix::fs::symlink(outside.path(), &link).unwrap();
    assert_eq!(
        install::record_integrity_failure(&link),
        Err(Error::UnsafePath)
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

struct Request {
    path: String,
    range: Option<String>,
}
struct Reply {
    status: u16,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
    /// Send only this many body bytes, then hold the connection open.
    stall_after: Option<usize>,
}
impl Reply {
    fn ok(body: &[u8]) -> Self {
        Self {
            status: 200,
            headers: vec![],
            body: body.to_vec(),
            stall_after: None,
        }
    }
    fn redirect(location: String) -> Self {
        Self {
            status: 302,
            headers: vec![("Location", location)],
            body: vec![],
            stall_after: None,
        }
    }
}
/// Path and `Range` header of each request, in arrival order.
type RequestLog = Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;
struct Server {
    origin: String,
    requests: RequestLog,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
/// A loopback HTTP server that answers each request with `reply(request, origin)`.
async fn serve(reply: impl Fn(&Request, &str) -> Reply + Send + Sync + 'static) -> Server {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let reply = Arc::new(reply);
    let (log, served) = (requests.clone(), origin.clone());
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (log, reply, origin) = (log.clone(), reply.clone(), served.clone());
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                let path = lines
                    .next_line()
                    .await
                    .unwrap()
                    .unwrap()
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .to_owned();
                let mut range = None;
                while let Some(line) = lines.next_line().await.unwrap() {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(": ") {
                        if name.eq_ignore_ascii_case("range") {
                            range = Some(value.to_owned());
                        }
                    }
                }
                log.lock().unwrap().push((path.clone(), range.clone()));
                let answer = reply(&Request { path, range }, &origin);
                let mut head = format!(
                    "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                    answer.status,
                    answer.body.len()
                );
                for (name, value) in &answer.headers {
                    head += &format!("{name}: {value}\r\n");
                }
                write.write_all(format!("{head}\r\n").as_bytes()).await.ok();
                let sent = answer.stall_after.unwrap_or(answer.body.len());
                write.write_all(&answer.body[..sent]).await.ok();
                write.flush().await.ok();
                if answer.stall_after.is_some() {
                    std::future::pending::<()>().await;
                }
            });
        }
    });
    Server {
        origin,
        requests,
        task,
    }
}
fn on_loopback(url: &reqwest::Url) -> bool {
    url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
}
fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}
async fn fetch(
    server: &Server,
    path: &str,
    file: &Path,
    total: u64,
    cancel: &CancellationToken,
    emit: &(dyn Fn(u64) + Send + Sync),
) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    install::fetch(
        &client,
        on_loopback,
        &format!("{}{path}", server.origin),
        file,
        total,
        cancel,
        emit,
    )
    .await
}
/// Serves `data`, honouring a `bytes=N-` range with 206.
fn ranged(data: Vec<u8>) -> impl Fn(&Request, &str) -> Reply + Send + Sync + 'static {
    move |request, _| match request.range.as_deref() {
        Some(range) => {
            let from: usize = range
                .strip_prefix("bytes=")
                .and_then(|r| r.strip_suffix('-'))
                .unwrap()
                .parse()
                .unwrap();
            Reply {
                status: 206,
                headers: vec![(
                    "Content-Range",
                    format!("bytes {from}-{}/{}", data.len() - 1, data.len()),
                )],
                body: data[from..].to_vec(),
                stall_after: None,
            }
        }
        None => Reply::ok(&data),
    }
}
#[tokio::test]
async fn interrupted_download_resumes_with_a_range_request() {
    let data = content(300_000);
    let server = serve(ranged(data.clone())).await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fs::write(&file, &data[..120_000]).unwrap();
    let reached = std::sync::atomic::AtomicU64::new(0);
    fetch(
        &server,
        "/model",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|n| reached.store(n, std::sync::atomic::Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), data);
    assert_eq!(
        reached.load(std::sync::atomic::Ordering::Relaxed),
        data.len() as u64
    );
    let requests = server.requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].1.as_deref(), Some("bytes=120000-"));
}
#[tokio::test]
async fn server_that_ignores_range_restarts_the_file() {
    let data = content(300_000);
    let whole = data.clone();
    let server = serve(move |_, _| Reply::ok(&whole)).await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fs::write(&file, &data[..120_000]).unwrap();
    fetch(
        &server,
        "/model",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), data);
    assert_eq!(
        server.requests.lock().unwrap()[0].1.as_deref(),
        Some("bytes=120000-")
    );
}
#[tokio::test]
async fn cancelling_keeps_the_partial_and_the_next_attempt_finishes_it() {
    let data = content(300_000);
    let first = data.clone();
    let stalled = serve(move |_, _| Reply {
        stall_after: Some(100_000),
        ..Reply::ok(&first)
    })
    .await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    let cancel = CancellationToken::new();
    let cancelling = cancel.clone();
    let result = fetch(
        &stalled,
        "/model",
        &file,
        data.len() as u64,
        &cancel,
        &|n| {
            if n >= 100_000 {
                cancelling.cancel();
            }
        },
    )
    .await;
    assert_eq!(result, Err(Error::Cancelled));
    assert_eq!(fs::read(&file).unwrap(), data[..100_000]);
    let server = serve(ranged(data.clone())).await;
    fetch(
        &server,
        "/model",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), data);
    assert_eq!(
        server.requests.lock().unwrap()[0].1.as_deref(),
        Some("bytes=100000-")
    );
}
#[tokio::test]
async fn redirect_to_an_allowed_host_is_followed_with_the_range() {
    let data = content(50_000);
    let served = data.clone();
    let server = serve(move |request, origin| {
        if request.path == "/start" {
            Reply::redirect(format!("{origin}/cdn/model"))
        } else {
            ranged(served.clone())(request, origin)
        }
    })
    .await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fs::write(&file, &data[..10_000]).unwrap();
    fetch(
        &server,
        "/start",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), data);
    let requests = server.requests.lock().unwrap();
    assert_eq!(requests[1].0, "/cdn/model");
    assert_eq!(requests[1].1.as_deref(), Some("bytes=10000-"));
}
#[tokio::test]
async fn redirect_to_a_host_off_the_allowlist_is_refused_before_connecting() {
    let server = serve(|_, origin| {
        // The same loopback server under a name the allowlist does not contain.
        Reply::redirect(format!(
            "{}/elsewhere",
            origin.replace("127.0.0.1", "localhost")
        ))
    })
    .await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    let result = fetch(
        &server,
        "/start",
        &file,
        10,
        &CancellationToken::new(),
        &|_| {},
    )
    .await;
    assert_eq!(result, Err(Error::Download));
    assert!(!file.exists());
    assert_eq!(server.requests.lock().unwrap().len(), 1);
}
#[test]
fn download_hosts_are_https_and_on_the_allowlist() {
    let url = |u: &str| reqwest::Url::parse(u).unwrap();
    assert!(install::allowed(&url(catalog::RUNTIME_URL)));
    for p in CATALOG {
        assert!(install::allowed(&url(p.download_url)), "{}", p.id);
    }
    assert!(!install::allowed(&url("http://huggingface.co/model.gguf")));
    assert!(!install::allowed(&url("https://example.com/model.gguf")));
    assert!(!install::allowed(&url(
        "https://user@huggingface.co/model.gguf"
    )));
}
#[tokio::test]
async fn file_that_fails_its_hash_is_discarded_and_a_good_one_is_kept() {
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fs::write(&file, b"abc").unwrap();
    let cancel = CancellationToken::new();
    let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    install::verified(&file, abc, &cancel).await.unwrap();
    assert!(file.exists());
    fs::write(&file, b"abd").unwrap();
    assert_eq!(
        install::verified(&file, abc, &cancel).await,
        Err(Error::Integrity)
    );
    assert!(!file.exists());
}
#[test]
fn restart_keeps_only_partials_of_pinned_artifacts() {
    let dir = canonical_temp();
    let staging = dir.path().join("staging");
    fs::create_dir(&staging).unwrap();
    let pinned = "a".repeat(64);
    fs::write(staging.join(format!("{pinned}.part")), b"kept").unwrap();
    fs::write(staging.join(format!("{}.part", "b".repeat(64))), b"stale").unwrap();
    fs::create_dir(staging.join("install-xyz")).unwrap();
    fs::write(staging.join("install-xyz/model.gguf"), b"stage leftover").unwrap();
    install::clear_staging(&staging, &[pinned.as_str()]).unwrap();
    let left: Vec<_> = fs::read_dir(&staging)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, vec![format!("{pinned}.part")]);
}
type Refusal = fn() -> Reply;
/// Refuses any ranged request with `refusal`, and serves `data` whole otherwise.
fn refusing_range(
    data: Vec<u8>,
    refusal: Refusal,
) -> impl Fn(&Request, &str) -> Reply + Send + Sync + 'static {
    move |request, _| match request.range {
        Some(_) => refusal(),
        None => Reply::ok(&data),
    }
}
#[tokio::test]
async fn a_refused_ranged_reply_discards_the_partial_so_the_next_attempt_starts_clean() {
    let data = content(300_000);
    let total = data.len() as u64;
    let refusals: Vec<(&str, Refusal)> = vec![
        ("unknown total in Content-Range", || Reply {
            status: 206,
            headers: vec![("Content-Range", "bytes 120000-299999/*".into())],
            body: vec![0; 180_000],
            stall_after: None,
        }),
        ("range not satisfiable", || Reply {
            status: 416,
            headers: vec![],
            body: vec![],
            stall_after: None,
        }),
        ("content encoding", || Reply {
            headers: vec![("Content-Encoding", "gzip".into())],
            ..Reply::ok(&[0; 300_000])
        }),
        ("wrong length", || Reply::ok(&[0; 1000])),
        ("server error", || Reply {
            status: 503,
            headers: vec![],
            body: vec![],
            stall_after: None,
        }),
    ];
    for (name, refusal) in refusals {
        let server = serve(refusing_range(data.clone(), refusal)).await;
        let dir = canonical_temp();
        let file = dir.path().join("a.part");
        fs::write(&file, &data[..120_000]).unwrap();
        let cancel = CancellationToken::new();
        let first = fetch(&server, "/model", &file, total, &cancel, &|_| {}).await;
        assert_eq!(first, Err(Error::Download), "{name}");
        assert!(!file.exists(), "{name}");
        fetch(&server, "/model", &file, total, &cancel, &|_| {})
            .await
            .unwrap();
        assert_eq!(fs::read(&file).unwrap(), data, "{name}");
        assert_eq!(server.requests.lock().unwrap()[1].1, None, "{name}");
    }
}
#[tokio::test]
async fn an_unsolicited_partial_reply_to_a_fresh_download_is_a_fresh_write() {
    let data = content(50_000);
    let served = data.clone();
    let server = serve(move |_, _| Reply {
        status: 206,
        headers: vec![("Content-Range", "bytes 0-49999/50000".into())],
        body: served.clone(),
        stall_after: None,
    })
    .await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fetch(
        &server,
        "/model",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), data);
}
#[tokio::test]
async fn a_partial_longer_than_the_artifact_is_discarded_and_downloaded_again() {
    let data = content(50_000);
    let server = serve(ranged(data.clone())).await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fs::write(&file, content(60_000)).unwrap();
    fetch(
        &server,
        "/model",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), data);
    assert_eq!(server.requests.lock().unwrap()[0].1, None);
}
#[tokio::test]
async fn a_complete_partial_goes_straight_to_verification() {
    let data = content(50_000);
    let server = serve(ranged(data.clone())).await;
    let dir = canonical_temp();
    let file = dir.path().join("a.part");
    fs::write(&file, &data).unwrap();
    let reached = std::sync::atomic::AtomicU64::new(0);
    fetch(
        &server,
        "/model",
        &file,
        data.len() as u64,
        &CancellationToken::new(),
        &|n| reached.store(n, std::sync::atomic::Ordering::Relaxed),
    )
    .await
    .unwrap();
    assert!(server.requests.lock().unwrap().is_empty());
    assert_eq!(
        reached.load(std::sync::atomic::Ordering::Relaxed),
        data.len() as u64
    );
}
#[tokio::test]
async fn every_hop_is_checked_so_a_redirect_cannot_change_the_scheme() {
    // Real TLS needs a certificate, so the loop is shown with the opposite rule:
    // plain http is the only scheme allowed, and a redirect to https is refused.
    fn http_only(url: &reqwest::Url) -> bool {
        url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
    }
    let server = serve(|_, origin| Reply::redirect(origin.replace("http://", "https://"))).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let dir = canonical_temp();
    let result = install::fetch(
        &client,
        http_only,
        &format!("{}/model", server.origin),
        &dir.path().join("a.part"),
        10,
        &CancellationToken::new(),
        &|_| {},
    )
    .await;
    assert_eq!(result, Err(Error::Download));
    assert_eq!(server.requests.lock().unwrap().len(), 1);
}
#[test]
fn the_allowlist_requires_https_on_port_443() {
    let url = |u: &str| reqwest::Url::parse(u).unwrap();
    assert!(install::allowed(&url("https://huggingface.co/a")));
    assert!(install::allowed(&url("https://huggingface.co:443/a")));
    assert!(!install::allowed(&url("https://huggingface.co:8443/a")));
    assert!(!install::allowed(&url("http://huggingface.co/a")));
}
fn set_age(path: &Path, age: Duration) {
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - age)
        .unwrap();
}
#[test]
fn partials_that_are_old_or_belong_to_installed_models_do_not_survive_a_restart() {
    let dir = canonical_temp();
    let staging = dir.path().join("staging");
    fs::create_dir(&staging).unwrap();
    let pinned = "a".repeat(64);
    let part = staging.join(format!("{pinned}.part"));
    fs::write(&part, b"partial").unwrap();
    set_age(&part, Duration::from_secs(6 * 24 * 3600));
    install::clear_staging(&staging, &[pinned.as_str()]).unwrap();
    assert!(part.exists());
    set_age(&part, Duration::from_secs(8 * 24 * 3600));
    install::clear_staging(&staging, &[pinned.as_str()]).unwrap();
    assert!(!part.exists());

    let root = canonical_temp();
    let hash = |id| CATALOG.iter().find(|p| p.id == id).unwrap().sha256;
    fs::create_dir_all(root.path().join("staging")).unwrap();
    for id in [SMALL_ID, LARGE_ID] {
        fs::write(
            root.path().join(format!("staging/{}.part", hash(id))),
            b"partial",
        )
        .unwrap();
    }
    fs::create_dir(root.path().join(SMALL_ID)).unwrap();
    BundledRewriteService::new(root.path(), SharedInferenceGate::new()).unwrap();
    assert!(!root
        .path()
        .join(format!("staging/{}.part", hash(SMALL_ID)))
        .exists());
    assert!(root
        .path()
        .join(format!("staging/{}.part", hash(LARGE_ID)))
        .exists());
}
#[test]
fn removing_a_model_deletes_its_partial_download() {
    let root = canonical_temp();
    let service = BundledRewriteService::new(root.path(), SharedInferenceGate::new()).unwrap();
    let sha256 = CATALOG.iter().find(|p| p.id == SMALL_ID).unwrap().sha256;
    let part = root.path().join(format!("staging/{sha256}.part"));
    fs::write(&part, b"partial").unwrap();
    service.remove(SMALL_ID).unwrap();
    assert!(!part.exists());
}
#[test]
fn the_on_device_route_runs_high_as_medium_and_keeps_low_and_medium() {
    use jargon_compose::Level;
    assert_eq!(route_level(Level::High), Level::Medium);
    assert_eq!(route_level(Level::Medium), Level::Medium);
    assert_eq!(route_level(Level::Low), Level::Low);
}
