use crate::{
    catalog::{ARCHIVE_PREFIX, FILES, MANIFEST_VERSION},
    lock, CancellationToken, Result, SpeechError, SpeechModelArtifact, SpeechService,
};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InstallPhase {
    Downloading,
    Copying,
    Verifying,
    Extracting,
    Activating,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub model_id: String,
    pub phase: InstallPhase,
    pub completed_bytes: u64,
    pub total_bytes: u64,
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    schema_version: u32,
    id: String,
    archive_sha256: String,
    runtime: String,
}
struct Staging(std::path::PathBuf);
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(SpeechError::UnsafeArchive(
            "symlink in model storage".into(),
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn atomic_file(root: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let tmp = root.join(format!(".{name}.tmp"));
    reject_symlink(&tmp)?;
    reject_symlink(&root.join(name))?;
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(tmp, root.join(name))?;
    File::open(root)?.sync_all()?;
    Ok(())
}
fn check_space(required: u64, available: u64) -> Result<()> {
    if available < required {
        Err(SpeechError::DiskSpace {
            required,
            available,
        })
    } else {
        Ok(())
    }
}
fn copy_bounded(
    mut reader: impl Read,
    path: &Path,
    total: u64,
    cancel: &CancellationToken,
    progress: impl Fn(u64),
) -> Result<()> {
    let mut out = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut bytes = 0;
    let mut buf = [0u8; 262144];
    loop {
        cancel.check()?;
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                cancel.check()?;
                return Err(e.into());
            }
        };
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > total {
            return Err(SpeechError::HashMismatch(
                "archive exceeds catalog size".into(),
            ));
        }
        out.write_all(&buf[..n])?;
        progress(bytes);
    }
    cancel.check()?;
    if bytes != total {
        return Err(SpeechError::HashMismatch(
            "archive size differs from catalog".into(),
        ));
    }
    out.sync_all()?;
    Ok(())
}

/// What the download thread tells the receiver, in order.
enum Download {
    /// The response is accepted; its body continues the file at `offset`.
    Started {
        offset: u64,
    },
    Chunk(Vec<u8>),
    Finished,
}
/// A pinned artifact is downloaded into `<sha256>.part` and keeps what has arrived,
/// so a dropped connection or a cancel continues from there instead of restarting.
/// A file that fails its hash, or that the server answers inconsistently, is thrown
/// away.
pub(crate) fn partial_path(staging: &Path, sha256: &str) -> PathBuf {
    staging.join(format!("{sha256}.part"))
}
/// A partial download nobody has continued for this long is abandoned.
const MAX_PARTIAL_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Empties the staging folder of everything except partial downloads of the
/// artifacts in `pinned` that were touched within `MAX_PARTIAL_AGE`, creating it
/// when missing.
pub(crate) fn clear_staging(staging: &Path, pinned: &[&str]) -> Result<()> {
    reject_symlink(staging)?;
    if !staging.exists() {
        return Ok(fs::create_dir(staging)?);
    }
    for entry in fs::read_dir(staging)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let resumable = kind.is_file()
            && entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".part"))
                .is_some_and(|sha256| pinned.contains(&sha256))
            && entry
                .metadata()?
                .modified()?
                .elapsed()
                .is_ok_and(|age| age < MAX_PARTIAL_AGE);
        if resumable {
            continue;
        }
        if kind.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}
fn open_partial(path: &Path, offset: u64) -> Result<File> {
    reject_symlink(path)?;
    if offset == 0 {
        return Ok(OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?);
    }
    let file = OpenOptions::new().append(true).open(path)?;
    if file.metadata()?.len() != offset {
        return Err(SpeechError::Download(
            "partial download changed while resuming".into(),
        ));
    }
    Ok(file)
}
fn receive_download(
    receiver: mpsc::Receiver<Result<Download>>,
    path: &Path,
    total: u64,
    cancel: &CancellationToken,
    progress: &dyn Fn(u64),
) -> Result<()> {
    let mut output: Option<File> = None;
    let mut bytes = 0u64;
    loop {
        cancel.check()?;
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(Ok(Download::Started { offset })) => {
                output = Some(open_partial(path, offset)?);
                bytes = offset;
                progress(bytes);
            }
            Ok(Ok(Download::Chunk(chunk))) => {
                let output = output
                    .as_mut()
                    .ok_or_else(|| SpeechError::Download("download worker stopped".into()))?;
                bytes += chunk.len() as u64;
                if bytes > total {
                    return Err(SpeechError::HashMismatch(
                        "archive exceeds catalog size".into(),
                    ));
                }
                output.write_all(&chunk)?;
                progress(bytes);
            }
            Ok(Ok(Download::Finished)) => break,
            Ok(Err(error)) => return Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(SpeechError::Download("download worker stopped".into()));
            }
        }
    }
    cancel.check()?;
    if bytes != total {
        return Err(SpeechError::Download(
            "connection closed before the archive was complete".into(),
        ));
    }
    output
        .ok_or_else(|| SpeechError::Download("download worker stopped".into()))?
        .sync_all()?;
    Ok(())
}
fn hash_file(path: &Path, cancel: &CancellationToken) -> Result<String> {
    reject_symlink(path)?;
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 262144];
    loop {
        cancel.check()?;
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
pub(crate) fn validate_manifest(path: &Path, artifact: &SpeechModelArtifact) -> Result<()> {
    reject_symlink(path)?;
    if !path.exists() {
        return Err(SpeechError::NotInstalled(artifact.id.into()));
    }
    let manifest = path.join("manifest.json");
    reject_symlink(&manifest)?;
    if fs::metadata(&manifest)
        .map(|m| m.len() > 8192)
        .unwrap_or(false)
    {
        return Err(SpeechError::StaleManifest);
    }
    let bytes = fs::read(manifest).map_err(|_| SpeechError::StaleManifest)?;
    let m: Manifest = serde_json::from_slice(&bytes).map_err(|_| SpeechError::StaleManifest)?;
    if m.schema_version != MANIFEST_VERSION
        || m.id != artifact.id
        || m.archive_sha256 != artifact.sha256
        || m.runtime != artifact.runtime
    {
        return Err(SpeechError::StaleManifest);
    }
    for (name, size, _) in crate::catalog::files(artifact) {
        let file = path.join(name);
        reject_symlink(&file)?;
        let meta = fs::metadata(file).map_err(|_| SpeechError::StaleManifest)?;
        if !meta.is_file() || meta.len() != *size {
            return Err(SpeechError::HashMismatch((*name).into()));
        }
    }
    Ok(())
}
pub(crate) fn verify_installed(
    path: &Path,
    artifact: &SpeechModelArtifact,
    cancel: &CancellationToken,
) -> Result<()> {
    validate_manifest(path, artifact)?;
    for (name, _, hash) in crate::catalog::files(artifact) {
        if hash_file(&path.join(name), cancel)? != *hash {
            return Err(SpeechError::HashMismatch((*name).into()));
        }
    }
    Ok(())
}
// Never call Archive::unpack: validate each path/type/size against this exact
// pinned artifact, then create the basename ourselves. Links/devices rejected.
fn extract(
    archive: &Path,
    destination: &Path,
    cancel: &CancellationToken,
    progress: impl Fn(u64),
) -> Result<()> {
    let mut tar = tar::Archive::new(GzDecoder::new(File::open(archive)?));
    let mut seen = HashSet::new();
    let mut bytes = 0;
    for entry in tar.entries()? {
        cancel.check()?;
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let components = path.components().collect::<Vec<_>>();
        if components
            .iter()
            .any(|c| !matches!(c, Component::Normal(_)))
            || components.is_empty()
            || components.len() > 2
            || components[0].as_os_str() != ARCHIVE_PREFIX
        {
            return Err(SpeechError::UnsafeArchive(path.display().to_string()));
        }
        if components.len() == 1 && entry.header().entry_type().is_dir() {
            continue;
        }
        if components.len() != 2 || !entry.header().entry_type().is_file() {
            return Err(SpeechError::UnsafeArchive(path.display().to_string()));
        }
        let name = components[1]
            .as_os_str()
            .to_str()
            .ok_or_else(|| SpeechError::UnsafeArchive("non-UTF8 entry".into()))?;
        // The canonical macOS-created archive includes AppleDouble metadata.
        // It is discarded, never extracted or treated as a model component.
        if let Some(base) = name.strip_prefix("._") {
            if FILES.iter().any(|(n, _, _)| *n == base) && entry.size() <= 4096 {
                continue;
            }
        }
        let Some((_, size, hash)) = FILES.iter().find(|(n, _, _)| *n == name) else {
            return Err(SpeechError::UnsafeArchive(name.into()));
        };
        if !seen.insert(name.to_owned()) || entry.size() != *size {
            return Err(SpeechError::UnsafeArchive(name.into()));
        }
        copy_bounded(&mut entry, &destination.join(name), *size, cancel, |n| {
            progress(bytes + n)
        })?;
        if hash_file(&destination.join(name), cancel)? != *hash {
            return Err(SpeechError::HashMismatch(name.into()));
        }
        bytes += size;
    }
    if seen.len() != FILES.len() {
        return Err(SpeechError::UnsafeArchive(
            "missing required model files".into(),
        ));
    }
    Ok(())
}
impl SpeechService {
    fn install(
        &self,
        id: &str,
        cancel: &CancellationToken,
        progress: impl Fn(InstallProgress),
        input: impl FnOnce(&Path, &dyn Fn(u64)) -> Result<()>,
        phase: InstallPhase,
        resumable: Option<PathBuf>,
    ) -> Result<()> {
        let artifact = Self::artifact(id)?;
        let _op = self.begin(id, "installing")?;
        cancel.check()?;
        let target = self.model_path(id);
        reject_symlink(&target)?;
        if target.exists() {
            return Err(SpeechError::AlreadyInstalled);
        }
        check_space(
            artifact.required_free_bytes,
            fs2::available_space(&self.inner.root)?,
        )?;
        let stage = self.inner.root.join("staging").join(id);
        reject_symlink(&stage)?;
        fs::create_dir(&stage)?;
        let _cleanup = Staging(stage.clone());
        // A download that can resume lives outside the throwaway stage.
        let archive = resumable.unwrap_or_else(|| stage.join("model.tar.gz"));
        let emit = |phase: InstallPhase, completed_bytes, total_bytes| {
            if let Ok(mut state) = lock(&self.inner.operation) {
                if let Some(s) = state.as_mut() {
                    s.phase = format!("{phase:?}").to_lowercase();
                }
            }
            progress(InstallProgress {
                model_id: id.into(),
                phase,
                completed_bytes,
                total_bytes,
            });
        };
        emit(phase.clone(), 0, artifact.download_bytes);
        input(&archive, &|n| {
            emit(phase.clone(), n, artifact.download_bytes)
        })?;
        cancel.check()?;
        emit(InstallPhase::Verifying, 0, artifact.download_bytes);
        if hash_file(&archive, cancel)? != artifact.sha256 {
            // Never resume or trust a file that is not the pinned artifact. A file
            // that cannot be deleted is refused again next time; the hash failure
            // is the error to report.
            fs::remove_file(&archive).ok();
            return Err(SpeechError::HashMismatch("archive".into()));
        }
        emit(
            InstallPhase::Verifying,
            artifact.download_bytes,
            artifact.download_bytes,
        );
        let extracted = stage.join("verified");
        fs::create_dir(&extracted)?;
        emit(InstallPhase::Extracting, 0, artifact.installed_bytes);
        match artifact.format {
            crate::ArtifactFormat::TarGzip => {
                extract(&archive, &extracted, cancel, |n| {
                    emit(InstallPhase::Extracting, n, artifact.installed_bytes)
                })?;
                fs::remove_file(&archive)?;
            }
            crate::ArtifactFormat::Ggml => {
                // Hash already verified; validate the GGML format marker before
                // moving the exact single-file artifact into its atomic directory.
                let mut magic = [0u8; 4];
                File::open(&archive)?.read_exact(&mut magic)?;
                if magic != 0x67676d6cu32.to_le_bytes() {
                    return Err(SpeechError::UnsafeArchive(
                        "Expected Whisper GGML format".into(),
                    ));
                }
                fs::rename(
                    &archive,
                    extracted.join(crate::catalog::files(artifact)[0].0),
                )?;
                emit(
                    InstallPhase::Extracting,
                    artifact.installed_bytes,
                    artifact.installed_bytes,
                );
            }
        }
        let manifest = Manifest {
            schema_version: MANIFEST_VERSION,
            id: id.into(),
            archive_sha256: artifact.sha256.into(),
            runtime: artifact.runtime.into(),
        };
        atomic_file(
            &extracted,
            "manifest.json",
            &serde_json::to_vec(&manifest).map_err(|_| SpeechError::StaleManifest)?,
        )?;
        cancel.check()?;
        emit(InstallPhase::Activating, 0, 1);
        cancel.check()?;
        // Staging and final directories share a filesystem; activation is one
        // rename. Selection is deliberately a separate explicit host action.
        fs::rename(extracted, target)?;
        File::open(&self.inner.root)?.sync_all()?;
        emit(InstallPhase::Activating, 1, 1);
        Ok(())
    }
    pub fn import_archive(
        &self,
        id: &str,
        path: impl AsRef<Path>,
        cancel: &CancellationToken,
        progress: impl Fn(InstallProgress),
    ) -> Result<()> {
        let artifact = Self::artifact(id)?;
        // Open once: copying from the handle protects against path replacement.
        // Hash and exact layout checks are identical to downloaded artifacts.
        let source = File::open(path.as_ref())?;
        if !source.metadata()?.is_file() || source.metadata()?.len() != artifact.download_bytes {
            return Err(SpeechError::HashMismatch(
                "archive size differs from catalog".into(),
            ));
        }
        self.install(
            id,
            cancel,
            progress,
            |archive, emit| copy_bounded(source, archive, artifact.download_bytes, cancel, emit),
            InstallPhase::Copying,
            None,
        )
    }
    pub fn install_download(
        &self,
        id: &str,
        cancel: &CancellationToken,
        progress: impl Fn(InstallProgress),
    ) -> Result<()> {
        let artifact = Self::artifact(id)?;
        let partial = partial_path(&self.inner.root.join("staging"), artifact.sha256);
        self.install(
            id,
            cancel,
            progress,
            |archive, emit| {
                cancel.check()?;
                download(
                    hardened_client()?,
                    allowed,
                    artifact.download_url,
                    archive,
                    artifact.download_bytes,
                    cancel,
                    emit,
                )
            },
            InstallPhase::Downloading,
            Some(partial),
        )
    }
}

/// Where a pinned download may be served from, directly or by redirect: this project's
/// release downloads on GitHub, and the host GitHub redirects a release asset to.
fn allowed(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && match url.host_str() {
            Some("github.com") => url
                .path()
                .starts_with("/Invictus2347/Jargon/releases/download/"),
            Some("release-assets.githubusercontent.com") => true,
            _ => false,
        }
}

/// The client for pinned downloads: https only, no proxy and no automatic redirects,
/// which `stream` follows itself, one allowlisted hop at a time.
fn hardened_client() -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(15 * 60))
        .build()
        .map_err(|error| SpeechError::Download(error.without_url().to_string()))
}

/// Downloads into `partial`, continuing what is already there. The network runs on
/// its own thread so that cancelling never waits on a stalled connection.
fn download(
    client: reqwest::blocking::Client,
    allow: fn(&reqwest::Url) -> bool,
    url: &str,
    partial: &Path,
    total: u64,
    cancel: &CancellationToken,
    progress: &dyn Fn(u64),
) -> Result<()> {
    reject_symlink(partial)?;
    let mut have = match fs::metadata(partial) {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => return Err(SpeechError::UnsafeArchive("partial download".into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    if have > total {
        fs::remove_file(partial)?;
        have = 0;
    }
    if have == total {
        progress(total);
        return Ok(());
    }
    let (sender, receiver) = mpsc::sync_channel(2);
    let url = url.to_owned();
    let kept = partial.to_owned();
    thread::Builder::new()
        .name("jargon-model-download".into())
        .spawn(move || {
            if let Err(error) = stream(&client, allow, &url, &kept, have, total, &sender) {
                // A receiver that is gone has stopped listening; nothing is lost.
                sender.send(Err(error)).ok();
            }
        })?;
    receive_download(receiver, partial, total, cancel, progress)
}

/// The server cannot continue this file; keeping it would fail the same way on
/// every attempt. The refusal, not a failed delete, is what is reported.
fn refuse(partial: &Path, reason: String) -> SpeechError {
    fs::remove_file(partial).ok();
    SpeechError::Download(reason)
}

/// Requests the rest of the file, following redirects only to URLs `allow` accepts.
/// A server that answers 200 instead of 206 ignored the range, so the file starts over.
fn stream(
    client: &reqwest::blocking::Client,
    allow: fn(&reqwest::Url) -> bool,
    url: &str,
    partial: &Path,
    have: u64,
    total: u64,
    sender: &mpsc::SyncSender<Result<Download>>,
) -> Result<()> {
    let failed = |error: reqwest::Error| SpeechError::Download(error.without_url().to_string());
    let mut url = reqwest::Url::parse(url).map_err(|e| SpeechError::Download(e.to_string()))?;
    let mut redirects = 0;
    let mut response = loop {
        // `allow` is checked on every hop, including the first.
        if !allow(&url) {
            return Err(SpeechError::Download(
                "Download host is not on the model catalog allowlist".into(),
            ));
        }
        let mut request = client
            .get(url.clone())
            .header("Accept-Encoding", "identity");
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let response = request.send().map_err(failed)?;
        if !response.status().is_redirection() {
            break response;
        }
        redirects += 1;
        if redirects > 5 {
            return Err(SpeechError::Download("Too many redirects".into()));
        }
        let Some(location) = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
        else {
            return Err(SpeechError::Download("Redirect without a location".into()));
        };
        url = url
            .join(location)
            .map_err(|e| SpeechError::Download(e.to_string()))?;
    };
    let status = response.status();
    let offset = if status == reqwest::StatusCode::PARTIAL_CONTENT {
        have
    } else {
        0
    };
    let range_matches = response
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        == Some(format!("bytes {have}-{}/{total}", total - 1).as_str());
    let accepted = match status {
        reqwest::StatusCode::PARTIAL_CONTENT => range_matches,
        reqwest::StatusCode::OK => true,
        _ => false,
    } && !response.headers().contains_key("content-encoding")
        && response
            .content_length()
            .is_none_or(|length| length == total - offset);
    if !accepted {
        return Err(refuse(partial, format!("Unusable reply (HTTP {status})")));
    }
    if sender.send(Ok(Download::Started { offset })).is_err() {
        return Ok(());
    }
    let mut buffer = [0u8; 262144];
    loop {
        let read = response.read(&mut buffer).map_err(|error| {
            SpeechError::Download(format!("Download interrupted ({})", error.kind()))
        })?;
        if read == 0 {
            break;
        }
        if sender
            .send(Ok(Download::Chunk(buffer[..read].to_vec())))
            .is_err()
        {
            return Ok(());
        }
    }
    sender.send(Ok(Download::Finished)).ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PARAKEET_ID;
    #[test]
    fn disk_errors_are_typed() {
        assert!(matches!(
            check_space(100, 99),
            Err(SpeechError::DiskSpace { .. })
        ));
        assert!(check_space(100, 100).is_ok());
        assert!(matches!(
            SpeechError::from(std::io::Error::from_raw_os_error(28)),
            SpeechError::DiskFull
        ));
    }

    #[test]
    fn download_receiver_cancels_while_network_worker_is_stalled() {
        let directory = tempfile::tempdir().unwrap();
        let (sender, receiver) = mpsc::sync_channel(3);
        sender.send(Ok(Download::Started { offset: 0 })).unwrap();
        sender.send(Ok(Download::Chunk(vec![1]))).unwrap();
        let cancel = CancellationToken::new();
        let cancelling = cancel.clone();
        let started = std::time::Instant::now();
        let result = receive_download(
            receiver,
            &directory.path().join("partial"),
            4,
            &cancel,
            &|_| {
                cancelling.cancel();
            },
        );
        drop(sender);
        assert!(matches!(result, Err(SpeechError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(1));

        let (sender, receiver) = mpsc::sync_channel(3);
        sender.send(Ok(Download::Started { offset: 0 })).unwrap();
        sender
            .send(Ok(Download::Chunk(b"too long".to_vec())))
            .unwrap();
        assert!(matches!(
            receive_download(
                receiver,
                &directory.path().join("oversize"),
                4,
                &CancellationToken::new(),
                &|_| {}
            ),
            Err(SpeechError::HashMismatch(_))
        ));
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
    type RequestLog = std::sync::Arc<std::sync::Mutex<Vec<(String, Option<String>)>>>;
    struct Server {
        origin: String,
        requests: RequestLog,
    }
    /// A loopback HTTP server that answers each request with `reply(request, origin)`.
    fn serve(reply: impl Fn(&Request, &str) -> Reply + Send + Sync + 'static) -> Server {
        use std::io::BufRead;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let reply = std::sync::Arc::new(reply);
        let (log, served) = (requests.clone(), origin.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let (log, reply, origin) = (log.clone(), reply.clone(), served.clone());
                thread::spawn(move || {
                    let mut lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
                    let path = lines
                        .next()
                        .unwrap()
                        .unwrap()
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .to_owned();
                    let mut range = None;
                    for line in lines.map_while(|l| l.ok()).take_while(|l| !l.is_empty()) {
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
                    stream.write_all(format!("{head}\r\n").as_bytes()).unwrap();
                    let sent = answer.stall_after.unwrap_or(answer.body.len());
                    stream.write_all(&answer.body[..sent]).ok();
                    stream.flush().ok();
                    if answer.stall_after.is_some() {
                        loop {
                            thread::park();
                        }
                    }
                });
            }
        });
        Server { origin, requests }
    }
    fn on_loopback(url: &reqwest::Url) -> bool {
        url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
    }
    fn body(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }
    fn test_client() -> reqwest::blocking::Client {
        reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }
    fn fetch(server: &Server, path: &str, file: &Path, total: u64) -> Result<()> {
        download(
            test_client(),
            on_loopback,
            &format!("{}{path}", server.origin),
            file,
            total,
            &CancellationToken::new(),
            &|_| {},
        )
    }
    /// Serves `content`, honouring a `bytes=N-` range with 206.
    fn ranged(content: Vec<u8>) -> impl Fn(&Request, &str) -> Reply + Send + Sync + 'static {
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
                        format!("bytes {from}-{}/{}", content.len() - 1, content.len()),
                    )],
                    body: content[from..].to_vec(),
                    stall_after: None,
                }
            }
            None => Reply::ok(&content),
        }
    }
    #[test]
    fn interrupted_download_resumes_with_a_range_request() {
        let content = body(300_000);
        let server = serve(ranged(content.clone()));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        fs::write(&file, &content[..120_000]).unwrap();
        let seen = std::cell::Cell::new(0);
        download(
            test_client(),
            on_loopback,
            &format!("{}/model", server.origin),
            &file,
            content.len() as u64,
            &CancellationToken::new(),
            &|n| seen.set(seen.get().max(n)),
        )
        .unwrap();
        assert_eq!(fs::read(&file).unwrap(), content);
        assert_eq!(seen.get(), content.len() as u64);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].1.as_deref(), Some("bytes=120000-"));
    }
    #[test]
    fn server_that_ignores_range_restarts_the_file() {
        let content = body(300_000);
        let whole = content.clone();
        let server = serve(move |_, _| Reply::ok(&whole));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        fs::write(&file, &content[..120_000]).unwrap();
        fetch(&server, "/model", &file, content.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), content);
        assert_eq!(
            server.requests.lock().unwrap()[0].1.as_deref(),
            Some("bytes=120000-")
        );
    }
    #[test]
    fn cancelling_keeps_the_partial_and_the_next_attempt_finishes_it() {
        let content = body(300_000);
        let (whole, first) = (content.clone(), content.clone());
        let stalled = serve(move |_, _| Reply {
            stall_after: Some(100_000),
            ..Reply::ok(&first)
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        let cancel = CancellationToken::new();
        let cancelling = cancel.clone();
        let result = download(
            test_client(),
            on_loopback,
            &format!("{}/model", stalled.origin),
            &file,
            content.len() as u64,
            &cancel,
            &|n| {
                if n >= 100_000 {
                    cancelling.cancel();
                }
            },
        );
        assert!(matches!(result, Err(SpeechError::Cancelled)));
        assert_eq!(fs::read(&file).unwrap(), content[..100_000]);
        let server = serve(ranged(whole));
        fetch(&server, "/model", &file, content.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), content);
        assert_eq!(
            server.requests.lock().unwrap()[0].1.as_deref(),
            Some("bytes=100000-")
        );
    }
    #[test]
    fn redirect_to_an_allowed_host_is_followed_with_the_range() {
        let content = body(50_000);
        let served = content.clone();
        let server = serve(move |request, origin| {
            if request.path == "/start" {
                Reply::redirect(format!("{origin}/cdn/model"))
            } else {
                ranged(served.clone())(request, origin)
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        fs::write(&file, &content[..10_000]).unwrap();
        fetch(&server, "/start", &file, content.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), content);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests[1].0, "/cdn/model");
        assert_eq!(requests[1].1.as_deref(), Some("bytes=10000-"));
    }
    #[test]
    fn redirect_to_a_host_off_the_allowlist_is_refused_before_connecting() {
        let server = serve(|_, origin| {
            // The same loopback server under a name the allowlist does not contain.
            Reply::redirect(format!(
                "{}/elsewhere",
                origin.replace("127.0.0.1", "localhost")
            ))
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        let result = fetch(&server, "/start", &file, 10);
        assert!(
            matches!(result, Err(SpeechError::Download(_))),
            "{result:?}"
        );
        assert!(!file.exists());
        assert_eq!(server.requests.lock().unwrap().len(), 1);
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
    #[test]
    fn a_refused_ranged_reply_discards_the_partial_so_the_next_attempt_starts_clean() {
        let data = body(300_000);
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
            let server = serve(refusing_range(data.clone(), refusal));
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("a.part");
            fs::write(&file, &data[..120_000]).unwrap();
            let first = fetch(&server, "/model", &file, total);
            assert!(matches!(first, Err(SpeechError::Download(_))), "{name}");
            assert!(!file.exists(), "{name}");
            fetch(&server, "/model", &file, total).unwrap();
            assert_eq!(fs::read(&file).unwrap(), data, "{name}");
            assert_eq!(server.requests.lock().unwrap()[1].1, None, "{name}");
        }
    }
    #[test]
    fn an_unsolicited_partial_reply_to_a_fresh_download_is_a_fresh_write() {
        let data = body(50_000);
        let served = data.clone();
        let server = serve(move |_, _| Reply {
            status: 206,
            headers: vec![("Content-Range", "bytes 0-49999/50000".into())],
            body: served.clone(),
            stall_after: None,
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        fetch(&server, "/model", &file, data.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), data);
    }
    #[test]
    fn a_partial_longer_than_the_artifact_is_discarded_and_downloaded_again() {
        let data = body(50_000);
        let server = serve(ranged(data.clone()));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        fs::write(&file, body(60_000)).unwrap();
        fetch(&server, "/model", &file, data.len() as u64).unwrap();
        assert_eq!(fs::read(&file).unwrap(), data);
        assert_eq!(server.requests.lock().unwrap()[0].1, None);
    }
    #[test]
    fn a_complete_partial_goes_straight_to_verification() {
        let data = body(50_000);
        let server = serve(ranged(data.clone()));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.part");
        fs::write(&file, &data).unwrap();
        let reached = std::cell::Cell::new(0);
        download(
            test_client(),
            on_loopback,
            &format!("{}/model", server.origin),
            &file,
            data.len() as u64,
            &CancellationToken::new(),
            &|n| reached.set(n),
        )
        .unwrap();
        assert!(server.requests.lock().unwrap().is_empty());
        assert_eq!(reached.get(), data.len() as u64);
    }
    #[test]
    fn every_hop_is_checked_so_a_redirect_cannot_change_the_scheme() {
        // Real TLS needs a certificate, so the loop is shown with the opposite rule:
        // plain http is the only scheme allowed, and a redirect to https is refused.
        fn http_only(url: &reqwest::Url) -> bool {
            url.scheme() == "http" && url.host_str() == Some("127.0.0.1")
        }
        let server = serve(|_, origin| Reply::redirect(origin.replace("http://", "https://")));
        let dir = tempfile::tempdir().unwrap();
        let result = download(
            test_client(),
            http_only,
            &format!("{}/model", server.origin),
            &dir.path().join("a.part"),
            10,
            &CancellationToken::new(),
            &|_| {},
        );
        assert!(matches!(result, Err(SpeechError::Download(_))));
        assert_eq!(server.requests.lock().unwrap().len(), 1);
    }
    #[test]
    fn the_allowlist_requires_https_on_port_443() {
        let url = |u: &str| reqwest::Url::parse(u).unwrap();
        assert!(allowed(&url(
            "https://release-assets.githubusercontent.com:443/a"
        )));
        assert!(!allowed(&url(
            "https://release-assets.githubusercontent.com:8443/a"
        )));
    }
    fn set_age(path: &Path, age: Duration) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - age)
            .unwrap();
    }
    #[test]
    fn partials_that_are_old_or_belong_to_installed_models_do_not_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("staging");
        fs::create_dir(&staging).unwrap();
        let pinned = "a".repeat(64);
        let part = staging.join(format!("{pinned}.part"));
        fs::write(&part, b"partial").unwrap();
        set_age(&part, Duration::from_secs(6 * 24 * 3600));
        clear_staging(&staging, &[pinned.as_str()]).unwrap();
        assert!(part.exists());
        set_age(&part, Duration::from_secs(8 * 24 * 3600));
        clear_staging(&staging, &[pinned.as_str()]).unwrap();
        assert!(!part.exists());

        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("staging")).unwrap();
        let (installed, wanted) = (&crate::CATALOG[0], &crate::CATALOG[1]);
        for artifact in [installed, wanted] {
            let part = partial_path(&root.path().join("staging"), artifact.sha256);
            fs::write(part, b"partial").unwrap();
        }
        fs::create_dir(root.path().join(installed.id)).unwrap();
        let service = SpeechService::new(root.path()).unwrap();
        let staging = service.inner.root.join("staging");
        assert!(!partial_path(&staging, installed.sha256).exists());
        assert!(partial_path(&staging, wanted.sha256).exists());
    }
    #[test]
    fn removing_a_model_deletes_its_partial_download() {
        let root = tempfile::tempdir().unwrap();
        let service = SpeechService::new(root.path()).unwrap();
        let artifact = &crate::CATALOG[1];
        let part = partial_path(&service.inner.root.join("staging"), artifact.sha256);
        fs::write(&part, b"partial").unwrap();
        assert!(matches!(
            service.remove(artifact.id),
            Err(SpeechError::NotInstalled(_))
        ));
        assert!(!part.exists());
    }
    #[test]
    fn download_hosts_are_https_and_on_the_allowlist() {
        let url = |u: &str| reqwest::Url::parse(u).unwrap();
        let ours = "github.com/Invictus2347/Jargon/releases/download/models-v1/ggml-small.bin";
        assert!(allowed(&url(&format!("https://{ours}"))));
        assert!(!allowed(&url(&format!("http://{ours}"))));
        assert!(!allowed(&url(&format!("https://user@{ours}"))));
        // Only this project's release downloads on github.com, not any repository's.
        assert!(!allowed(&url(
            "https://github.com/someone/else/releases/download/v1/ggml-small.bin"
        )));
        assert!(allowed(&url(
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2"
        )));
        assert!(!allowed(&url("https://example.com/ggml-small.bin")));
        for artifact in crate::CATALOG.iter() {
            assert!(allowed(&url(artifact.download_url)), "{}", artifact.id);
        }
    }
    #[test]
    fn archive_that_fails_its_hash_is_discarded_not_resumed() {
        let dir = tempfile::tempdir().unwrap();
        let service = SpeechService::new(dir.path()).unwrap();
        let artifact = &crate::CATALOG[1];
        let partial = partial_path(&service.inner.root.join("staging"), artifact.sha256);
        let result = service.install(
            artifact.id,
            &CancellationToken::new(),
            |_| {},
            |archive, _| Ok(fs::write(archive, b"not the model")?),
            InstallPhase::Downloading,
            Some(partial.clone()),
        );
        assert!(matches!(result, Err(SpeechError::HashMismatch(_))));
        assert!(!partial.exists());
        assert!(!dir.path().join(artifact.id).exists());
    }
    #[test]
    fn restart_keeps_only_partials_of_pinned_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("staging");
        fs::create_dir(&staging).unwrap();
        let pinned = "a".repeat(64);
        fs::write(staging.join(format!("{pinned}.part")), b"kept").unwrap();
        fs::write(staging.join(format!("{}.part", "b".repeat(64))), b"stale").unwrap();
        fs::write(staging.join("model.tar.gz"), b"stage leftover").unwrap();
        fs::create_dir(staging.join("whisper-small-f16")).unwrap();
        clear_staging(&staging, &[pinned.as_str()]).unwrap();
        let mut left: Vec<_> = fs::read_dir(&staging)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, vec![format!("{pinned}.part")]);
    }
    #[test]
    fn copy_cancellation_and_truncation_never_activate() {
        let d = tempfile::tempdir().unwrap();
        let c = CancellationToken::new();
        let out = d.path().join("partial");
        assert!(matches!(
            copy_bounded(&b"123"[..], &out, 4, &c, |_| {}),
            Err(SpeechError::HashMismatch(_))
        ));
        c.cancel();
        assert!(matches!(
            copy_bounded(&b"123"[..], &d.path().join("cancelled"), 3, &c, |_| {}),
            Err(SpeechError::Cancelled)
        ));
    }
    fn archive_entry(name: &str, kind: tar::EntryType) -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("test.tar.gz");
        let gz = flate2::write::GzEncoder::new(
            File::create(&path).unwrap(),
            flate2::Compression::default(),
        );
        let mut t = tar::Builder::new(gz);
        let mut h = tar::Header::new_gnu();
        // Raw header lets tests represent paths that the safe tar builder rejects.
        h.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        h.set_entry_type(kind);
        h.set_size(0);
        h.set_mode(0o644);
        h.set_cksum();
        t.append(&h, &b""[..]).unwrap();
        t.into_inner().unwrap().finish().unwrap();
        (d, path)
    }
    #[test]
    fn malicious_archive_paths_links_and_unknown_files_are_rejected() {
        for (name, kind) in [
            ("../escape", tar::EntryType::Regular),
            ("/absolute", tar::EntryType::Regular),
            (
                "parakeet-tdt-0.6b-v3-int8/../../../escape",
                tar::EntryType::Regular,
            ),
            (
                "parakeet-tdt-0.6b-v3-int8/encoder-model.int8.onnx",
                tar::EntryType::Symlink,
            ),
            ("parakeet-tdt-0.6b-v3-int8/device", tar::EntryType::Char),
            (
                "parakeet-tdt-0.6b-v3-int8/surprise",
                tar::EntryType::Regular,
            ),
        ] {
            let (d, a) = archive_entry(name, kind);
            let output = d.path().join("output");
            fs::create_dir(&output).unwrap();
            assert!(
                matches!(
                    extract(&a, &output, &CancellationToken::new(), |_| {}),
                    Err(SpeechError::UnsafeArchive(_))
                ),
                "{name}"
            );
            assert_eq!(fs::read_dir(output).unwrap().count(), 0);
        }
    }
    #[test]
    fn root_lock_recovery_and_selection_have_no_fallback() {
        let d = tempfile::tempdir().unwrap();
        let s = SpeechService::new(d.path()).unwrap();
        assert!(matches!(
            SpeechService::new(d.path()),
            Err(SpeechError::Busy)
        ));
        assert!(matches!(s.load(), Err(SpeechError::NoSelection)));
        assert!(matches!(
            s.select(PARAKEET_ID),
            Err(SpeechError::NotInstalled(_))
        ));
        assert!(s.select("../../escape").is_err());
        let stale = d.path().join("staging/partial");
        fs::write(&stale, b"bad").unwrap();
        drop(s);
        let s = SpeechService::new(d.path()).unwrap();
        assert!(!stale.exists());
        assert!(s.status().unwrap().selected_model_id.is_none());
    }
    #[test]
    fn stale_manifest_and_symlink_are_not_verified() {
        let d = tempfile::tempdir().unwrap();
        let model = d.path().join(PARAKEET_ID);
        fs::create_dir(&model).unwrap();
        fs::write(
            model.join("manifest.json"),
            br#"{"schema_version":0,"id":"wrong","archive_sha256":"fake","runtime":"other"}"#,
        )
        .unwrap();
        assert!(matches!(
            validate_manifest(&model, &crate::CATALOG[0]),
            Err(SpeechError::StaleManifest)
        ));
        #[cfg(unix)]
        {
            let link = d.path().join("link");
            std::os::unix::fs::symlink(&model, &link).unwrap();
            assert!(matches!(
                reject_symlink(&link),
                Err(SpeechError::UnsafeArchive(_))
            ));
        }
    }
    #[test]
    fn corrupt_selection_recovers_without_erasing_models() {
        for bad in [
            "broken json",
            r#"{"schema_version":99,"model_id":null}"#,
            r#"{"schema_version":1,"model_id":"obsolete-model"}"#,
        ] {
            let d = tempfile::tempdir().unwrap();
            fs::write(d.path().join("selection.json"), bad).unwrap();
            let preserved = d.path().join("user-kept-model");
            fs::create_dir(&preserved).unwrap();
            fs::write(preserved.join("marker"), b"keep").unwrap();
            let s = SpeechService::new(d.path()).unwrap();
            let status = s.status().unwrap();
            assert!(status.selected_model_id.is_none());
            assert!(status.selection_error.is_some());
            assert!(matches!(s.load(), Err(SpeechError::NoSelection)));
            assert_eq!(
                fs::read_to_string(d.path().join("selection.json")).unwrap(),
                bad
            );
            assert_eq!(fs::read(preserved.join("marker")).unwrap(), b"keep");
            s.save_selection(None).unwrap();
            assert!(s.status().unwrap().selection_error.is_none());
        }
    }
    #[test]
    fn service_is_send_sync_for_native_workers() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<SpeechService>();
    }
}
