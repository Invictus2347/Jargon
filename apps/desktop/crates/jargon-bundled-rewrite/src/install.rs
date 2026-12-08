use crate::{
    catalog::{self, ModelProfile},
    check, run, CancellationToken, Error, Result,
};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
pub(crate) fn finish_hash(h: Context) -> String {
    h.finish()
        .as_ref()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::Instant,
};
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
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
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    model_id: String,
    revision: u32,
    model_hash: String,
    runtime_hash: String,
}
pub(crate) fn safe(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(Error::UnsafePath),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
pub(crate) fn private_dir(path: &Path) -> Result<()> {
    safe(path)?;
    fs::create_dir_all(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    if fs::canonicalize(path)? != path {
        return Err(Error::UnsafePath);
    }
    Ok(())
}
pub(crate) fn atomic(root: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let tmp = root.join(format!(".{name}.{}", uuid::Uuid::new_v4()));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    safe(&root.join(name))?;
    fs::rename(tmp, root.join(name))?;
    File::open(root)?.sync_all()?;
    Ok(())
}
pub(crate) async fn hash(path: &Path, cancel: &CancellationToken) -> Result<String> {
    safe(path)?;
    let mut f = tokio::fs::File::open(path).await?;
    let mut h = Context::new(&SHA256);
    let mut buf = vec![0; 256 * 1024];
    loop {
        check(cancel)?;
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(finish_hash(h))
}
fn resolved<'a>(
    files: &'a [catalog::RuntimeFile],
    file: &'a catalog::RuntimeFile,
) -> Result<&'a catalog::RuntimeFile> {
    let mut current = file;
    for _ in 0..4 {
        if let Some(link) = &current.link {
            current = files
                .iter()
                .find(|f| &f.name == link)
                .ok_or(Error::Integrity)?;
        } else {
            return Ok(current);
        }
    }
    Err(Error::Integrity)
}
pub(crate) fn validate(path: &Path, p: &ModelProfile) -> Result<()> {
    safe(path)?;
    if !path.is_dir() {
        return Err(Error::NotInstalled);
    }
    if path.join("integrity-failed").exists() {
        return Err(Error::Integrity);
    }
    let mp = path.join("manifest.json");
    safe(&mp)?;
    if fs::metadata(&mp)?.len() > 4096 {
        return Err(Error::Integrity);
    }
    let m: Manifest = serde_json::from_slice(&fs::read(mp)?).map_err(|_| Error::Integrity)?;
    if m.schema_version != 1
        || m.model_id != p.id
        || m.revision != p.revision
        || m.model_hash != p.sha256
        || m.runtime_hash != catalog::RUNTIME_HASH
    {
        return Err(Error::Integrity);
    }
    safe(&path.join("model.gguf"))?;
    if fs::metadata(path.join("model.gguf"))?.len() != p.download_bytes {
        return Err(Error::Integrity);
    }
    let files = catalog::runtime_files();
    safe(&path.join("runtime"))?;
    for f in &files {
        let x = path.join("runtime").join(&f.name);
        safe(&x)?;
        if fs::metadata(x)?.len() != resolved(&files, f)?.size {
            return Err(Error::Integrity);
        }
    }
    Ok(())
}
pub(crate) fn record_integrity_failure(path: &Path) -> Result<()> {
    safe(path)?;
    if !path.is_dir() || fs::canonicalize(path)? != path {
        return Err(Error::UnsafePath);
    }
    atomic(path, "integrity-failed", b"reinstall_required")
}
pub(crate) async fn verify(
    path: &Path,
    p: &ModelProfile,
    cancel: &CancellationToken,
) -> Result<()> {
    validate(path, p)?;
    if hash(&path.join("model.gguf"), cancel).await? != p.sha256 {
        return Err(Error::Integrity);
    }
    let files = catalog::runtime_files();
    for f in &files {
        if hash(&path.join("runtime").join(&f.name), cancel)
            .await?
            .as_str()
            != resolved(&files, f)?
                .sha256
                .as_deref()
                .ok_or(Error::Integrity)?
        {
            return Err(Error::Integrity);
        }
    }
    Ok(())
}
pub(crate) async fn copy(
    source: &Path,
    target: &Path,
    bytes: u64,
    cancel: &CancellationToken,
    emit: &(dyn Fn(u64) + Send + Sync),
) -> Result<()> {
    let mut input = tokio::fs::File::open(source).await?;
    if !input.metadata().await?.is_file() || input.metadata().await?.len() != bytes {
        return Err(Error::Integrity);
    }
    let mut out = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)
        .await?;
    let mut buf = vec![0; 256 * 1024];
    let mut n = 0;
    loop {
        check(cancel)?;
        let count = input.read(&mut buf).await?;
        if count == 0 {
            break;
        }
        n += count as u64;
        if n > bytes {
            return Err(Error::Integrity);
        }
        out.write_all(&buf[..count]).await?;
        emit(n);
    }
    if n != bytes {
        return Err(Error::Integrity);
    }
    out.sync_all().await?;
    Ok(())
}
pub(crate) fn allowed(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(
            url.host_str(),
            Some(
                "github.com"
                    | "release-assets.githubusercontent.com"
                    | "huggingface.co"
                    | "cdn-lfs.huggingface.co"
                    | "cdn-lfs.hf.co"
                    | "cdn-lfs-us-1.hf.co"
                    | "us.aws.cdn.hf.co"
                    | "cas-bridge.xethub.hf.co"
            )
        )
}
/// A pinned artifact is downloaded into `<sha256>.part` and keeps what has arrived,
/// so a dropped connection or a cancel continues from there instead of restarting.
/// A file that fails its hash, or that the server answers inconsistently, is thrown
/// away.
pub(crate) fn partial(staging: &Path, sha256: &str) -> std::path::PathBuf {
    staging.join(format!("{sha256}.part"))
}
/// A partial download nobody has continued for this long is abandoned.
const MAX_PARTIAL_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Empties the staging folder of everything except partial downloads of the
/// artifacts in `pinned` that were touched within `MAX_PARTIAL_AGE`.
pub(crate) fn clear_staging(staging: &Path, pinned: &[&str]) -> Result<()> {
    safe(staging)?;
    if staging.exists() {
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
    }
    private_dir(staging)
}
pub(crate) fn discard(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        done => Ok(done?),
    }
}
/// Hashes the complete file. A file that is not the pinned artifact is deleted, so
/// it is never resumed or trusted again.
pub(crate) async fn verified(path: &Path, sha256: &str, cancel: &CancellationToken) -> Result<()> {
    if hash(path, cancel).await? == sha256 {
        return Ok(());
    }
    // A file that cannot be deleted is hashed and refused again next time; the
    // integrity error is the one to report.
    discard(path).ok();
    Err(Error::Integrity)
}
pub(crate) async fn download(
    url: &str,
    partial: &Path,
    bytes: u64,
    cancel: &CancellationToken,
    emit: &(dyn Fn(u64) + Send + Sync),
) -> Result<()> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| Error::Download)?;
    fetch(&client, allowed, url, partial, bytes, cancel, emit).await
}
/// Continues `partial` with a `Range` request. A server that answers 200 instead
/// of 206 ignored the range, so the file starts over rather than being appended to.
/// Redirects are followed only to URLs `allow` accepts.
pub(crate) async fn fetch(
    client: &reqwest::Client,
    allow: fn(&reqwest::Url) -> bool,
    url: &str,
    partial: &Path,
    bytes: u64,
    cancel: &CancellationToken,
    emit: &(dyn Fn(u64) + Send + Sync),
) -> Result<()> {
    safe(partial)?;
    let mut have = match tokio::fs::metadata(partial).await {
        Ok(m) if m.is_file() => m.len(),
        Ok(_) => return Err(Error::UnsafePath),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
        Err(e) => return Err(e.into()),
    };
    if have > bytes {
        discard(partial)?;
        have = 0;
    }
    if have == bytes {
        emit(bytes);
        return Ok(());
    }
    let mut url = reqwest::Url::parse(url).map_err(|_| Error::Download)?;
    let deadline = Instant::now() + Duration::from_secs(1800);
    let mut redirects = 0;
    let mut response = loop {
        if !allow(&url) {
            return Err(Error::Download);
        }
        let mut request = client
            .get(url.clone())
            .header("Accept-Encoding", "identity")
            .header("Cache-Control", "no-cache");
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let response = run(cancel, deadline, async {
            request.send().await.map_err(|_| Error::Download)
        })
        .await?;
        if response.status().is_redirection() {
            redirects += 1;
            if redirects > 5 {
                return Err(Error::Download);
            }
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or(Error::Download)?;
            url = url.join(location).map_err(|_| Error::Download)?;
            continue;
        }
        break response;
    };
    let status = response.status();
    let range_matches = response
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        == Some(format!("bytes {have}-{}/{bytes}", bytes - 1).as_str());
    let remaining = if status == reqwest::StatusCode::PARTIAL_CONTENT {
        bytes - have
    } else {
        bytes
    };
    let accepted = match status {
        reqwest::StatusCode::PARTIAL_CONTENT => range_matches,
        reqwest::StatusCode::OK => true,
        _ => false,
    } && !response.headers().contains_key("content-encoding")
        && response.content_length().is_none_or(|n| n == remaining);
    if !accepted {
        // The server cannot continue this file; keeping it would fail the same way
        // on every attempt. The refusal, not a failed delete, is what is reported.
        discard(partial).ok();
        return Err(Error::Download);
    }
    let resumed = have > 0 && status == reqwest::StatusCode::PARTIAL_CONTENT;
    let mut options = tokio::fs::OpenOptions::new();
    if resumed {
        options.append(true);
    } else {
        options.write(true).create(true).truncate(true);
    }
    let mut out = options.mode(0o600).open(partial).await?;
    let mut n = if resumed { have } else { 0 };
    let streamed = async {
        while let Some(chunk) = run(cancel, deadline, async {
            response.chunk().await.map_err(|_| Error::Download)
        })
        .await?
        {
            if n + chunk.len() as u64 > bytes {
                return Err(Error::Integrity);
            }
            out.write_all(&chunk).await?;
            n += chunk.len() as u64;
            emit(n);
        }
        Ok(())
    }
    .await;
    // A tokio file passes writes to a blocking thread and can lose the pending ones
    // when dropped, so flush even after an error: what arrived before an
    // interruption has to be on disk to be resumable.
    let flushed = out.flush().await;
    streamed?;
    flushed?;
    check(cancel)?;
    if n != bytes {
        return Err(Error::Download);
    }
    out.sync_all().await?;
    Ok(())
}
pub(crate) fn extract(archive: &Path, target: &Path, cancel: &CancellationToken) -> Result<()> {
    private_dir(target)?;
    let files = catalog::runtime_files();
    let mut seen = HashSet::new();
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(File::open(archive)?));
    for entry in tar.entries()? {
        check(cancel)?;
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let c: Vec<_> = path.components().collect();
        if c.iter().any(|x| !matches!(x, Component::Normal(_)))
            || c.is_empty()
            || c.len() > 2
            || c[0].as_os_str() != "llama-b11046"
        {
            return Err(Error::UnsafePath);
        }
        if c.len() == 1 && entry.header().entry_type().is_dir() {
            continue;
        }
        if c.len() != 2 {
            return Err(Error::UnsafePath);
        }
        let name = c[1].as_os_str().to_str().ok_or(Error::UnsafePath)?;
        let f = files
            .iter()
            .find(|f| f.name == name)
            .ok_or(Error::UnsafePath)?;
        if !seen.insert(name.to_owned()) {
            return Err(Error::UnsafePath);
        }
        if let Some(link) = &f.link {
            if !entry.header().entry_type().is_symlink()
                || entry.link_name()?.as_deref() != Some(Path::new(link))
                || entry.size() != 0
            {
                return Err(Error::UnsafePath);
            }
            continue;
        }
        if !entry.header().entry_type().is_file() || entry.size() != f.size {
            return Err(Error::Integrity);
        }
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(target.join(name))?;
        let mut h = Context::new(&SHA256);
        let mut buf = [0; 65536];
        let mut n = 0;
        loop {
            check(cancel)?;
            let count = entry.read(&mut buf)?;
            if count == 0 {
                break;
            }
            n += count as u64;
            h.update(&buf[..count]);
            out.write_all(&buf[..count])?;
        }
        if n != f.size || finish_hash(h) != f.sha256.as_deref().ok_or(Error::Integrity)? {
            return Err(Error::Integrity);
        }
        out.sync_all()?;
    }
    if seen.len() != files.len() {
        return Err(Error::Integrity);
    }
    for f in &files {
        if f.link.is_some() {
            fs::copy(
                target.join(&resolved(&files, f)?.name),
                target.join(&f.name),
            )?;
        }
    }
    Ok(())
}
pub(crate) fn manifest(root: &Path, p: &ModelProfile) -> Result<()> {
    atomic(
        root,
        "manifest.json",
        &serde_json::to_vec(&Manifest {
            schema_version: 1,
            model_id: p.id.into(),
            revision: p.revision,
            model_hash: p.sha256.into(),
            runtime_hash: catalog::RUNTIME_HASH.into(),
        })
        .map_err(|_| Error::State)?,
    )
}
