use super::*;
use ring::signature::{UnparsedPublicKey, ED25519};
use semver::Version;
use sha2::{Digest, Sha256};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path},
    sync::atomic::{AtomicBool, Ordering},
};
pub const TRUSTED_RELEASE_PREFIX: &str =
    "https://github.com/Invictus2347/Jargon/releases/download/";
pub const BUNDLE_ID: &str = "com.jargon.desktop";
pub const MAX_ARCHIVE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const MAX_EXPANDED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum StoreKind {
    Personal,
    History,
}
impl StoreKind {
    pub const ALL: [Self; 2] = [Self::Personal, Self::History];
    pub fn name(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::History => "history",
        }
    }
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct StoreUpgrade {
    pub kind: StoreKind,
    pub source_schema_min: u32,
    pub source_schema_max: u32,
    pub target_schema: u32,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreVersion {
    pub kind: StoreKind,
    pub schema_min: u32,
    pub schema_max: u32,
    pub active_schema: u32,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseManifest {
    pub schema_version: u32,
    pub version: String,
    pub build: u64,
    pub bundle_id: String,
    pub architecture: String,
    pub channel: String,
    pub artifact_url: String,
    pub artifact_bytes: u64,
    pub expanded_bytes: u64,
    pub artifact_sha256: String,
    pub developer_team_id: String,
    pub source_build_min: u64,
    pub stores: Vec<StoreUpgrade>,
    pub rollback_min_build: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRelease {
    pub key_id: String,
    pub manifest_json: String,
    pub signature_hex: String,
}
#[derive(Clone)]
pub struct ReleaseKey {
    pub id: String,
    pub ed25519: [u8; 32],
    pub first_build: u64,
    pub last_build: u64,
    pub revoked: bool,
}
#[derive(Clone)]
pub struct UpdateTrust {
    pub keys: Vec<ReleaseKey>,
    pub developer_team_id: Option<String>,
    pub channel: String,
    pub helper_admitted: bool,
}
impl Default for UpdateTrust {
    fn default() -> Self {
        Self {
            keys: vec![],
            developer_team_id: None,
            channel: "stable".into(),
            helper_admitted: false,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildCompatibility {
    pub version: String,
    pub build: u64,
    pub stores: Vec<StoreVersion>,
    pub accepted_build_floor: u64,
}
#[derive(Clone)]
pub struct AppIdentity {
    pub bundle_id: String,
    pub version: String,
    pub build: u64,
    pub developer_team_id: String,
    pub notarized: bool,
}
/// Only native verification may implement production admission. No renderer boolean is accepted.
pub trait AppVerifier {
    fn verify(&self, path: &Path, expected: &AppIdentity) -> Result<()>;
}
pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex<const N: usize>(value: &str) -> Result<[u8; N]> {
    if value.len() != N * 2 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UpdateError::Signature);
    }
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte =
            u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| UpdateError::Signature)?;
    }
    Ok(out)
}
pub fn verify_manifest(
    bytes: &[u8],
    trust: &UpdateTrust,
    current: &BuildCompatibility,
) -> Result<ReleaseManifest> {
    if trust.keys.is_empty() || trust.developer_team_id.is_none() {
        return Err(UpdateError::Unavailable);
    }
    if bytes.len() > 65536 {
        return Err(UpdateError::TooLarge);
    }
    let envelope: SignedRelease =
        serde_json::from_slice(bytes).map_err(|_| UpdateError::InvalidManifest)?;
    let key = trust
        .keys
        .iter()
        .find(|k| k.id == envelope.key_id && !k.revoked)
        .ok_or(UpdateError::Signature)?;
    let signature = hex::<64>(&envelope.signature_hex)?;
    UnparsedPublicKey::new(&ED25519, key.ed25519)
        .verify(envelope.manifest_json.as_bytes(), &signature)
        .map_err(|_| UpdateError::Signature)?;
    let manifest: ReleaseManifest =
        serde_json::from_str(&envelope.manifest_json).map_err(|_| UpdateError::InvalidManifest)?;
    let version = Version::parse(&manifest.version).map_err(|_| UpdateError::InvalidManifest)?;
    let installed = Version::parse(&current.version).map_err(|_| UpdateError::InvalidManifest)?;
    if manifest.schema_version != 1
        || manifest.bundle_id != BUNDLE_ID
        || manifest.architecture != "aarch64-apple-darwin"
        || manifest.channel != trust.channel
        || trust.developer_team_id.as_ref() != Some(&manifest.developer_team_id)
        || manifest.developer_team_id.len() != 10
        || !manifest
            .developer_team_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric())
        || (!version.pre.is_empty() && manifest.channel == "stable")
        || !version.build.is_empty()
    {
        return Err(UpdateError::InvalidManifest);
    }
    let expected = format!(
        "{TRUSTED_RELEASE_PREFIX}v{}/Jargon-{}-macos-aarch64.tar.gz",
        manifest.version, manifest.version
    );
    if manifest.artifact_url != expected {
        return Err(UpdateError::WrongOrigin);
    }
    if manifest.build <= current.build
        || manifest.build <= current.accepted_build_floor
        || version <= installed
        || manifest.build < key.first_build
        || manifest.build > key.last_build
        || manifest.source_build_min > current.build
        || manifest.rollback_min_build > current.build
    {
        return Err(UpdateError::Downgrade);
    }
    if manifest.stores.len() != 2 || current.stores.len() != 2 {
        return Err(UpdateError::IncompatibleSchema);
    }
    // Two stores each and both kinds present means each kind appears exactly once.
    for kind in StoreKind::ALL {
        let (Some(plan), Some(active)) = (
            manifest.stores.iter().find(|s| s.kind == kind),
            current.stores.iter().find(|s| s.kind == kind),
        ) else {
            return Err(UpdateError::IncompatibleSchema);
        };
        if plan.source_schema_min == 0
            || plan.source_schema_min > active.active_schema
            || plan.source_schema_max < active.active_schema
            || plan.target_schema < active.active_schema
            || plan.source_schema_min > plan.source_schema_max
            || active.schema_min > active.active_schema
            || active.schema_max < active.active_schema
        {
            return Err(UpdateError::IncompatibleSchema);
        }
    }
    if manifest.artifact_bytes == 0
        || manifest.artifact_bytes > MAX_ARCHIVE_BYTES
        || manifest.expanded_bytes == 0
        || manifest.expanded_bytes > MAX_EXPANDED_BYTES
        || hex::<32>(&manifest.artifact_sha256).is_err()
    {
        return Err(UpdateError::TooLarge);
    }
    Ok(manifest)
}
pub fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(UpdateError::Cancelled)
    } else {
        Ok(())
    }
}
pub fn regular(path: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_file() || m.file_type().is_symlink() {
        Err(UpdateError::UnsafePath)
    } else {
        Ok(m)
    }
}
pub fn open_regular(path: &Path) -> Result<File> {
    regular(path)?;
    Ok(OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?)
}
pub fn private_directory(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.file_type().is_symlink() || m.permissions().mode() & 0o022 != 0 {
        return Err(UpdateError::UnsafePath);
    }
    Ok(())
}
pub fn new_directory(path: &Path) -> Result<()> {
    fs::create_dir(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}
pub fn hash_file(path: &Path, limit: u64, cancel: &AtomicBool) -> Result<String> {
    let mut f = open_regular(path)?;
    if f.metadata()?.len() > limit {
        return Err(UpdateError::TooLarge);
    }
    let mut hash = Sha256::new();
    let mut count = 0u64;
    let mut buffer = [0; 65536];
    loop {
        check_cancel(cancel)?;
        let n = f.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        count = count.checked_add(n as u64).ok_or(UpdateError::TooLarge)?;
        if count > limit {
            return Err(UpdateError::TooLarge);
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub fn durable_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or(UpdateError::UnsafePath)?;
    private_directory(parent)?;
    let temporary = parent.join(format!(".write-{}", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    if path.exists() {
        regular(path)?;
    }
    fs::rename(&temporary, path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
pub fn copy_file(
    source: &Path,
    destination: &Path,
    limit: u64,
    cancel: &AtomicBool,
) -> Result<u64> {
    let mut input = open_regular(source)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination)?;
    let mut total = 0u64;
    let mut buffer = [0; 65536];
    loop {
        check_cancel(cancel)?;
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total = total.checked_add(n as u64).ok_or(UpdateError::TooLarge)?;
        if total > limit {
            return Err(UpdateError::TooLarge);
        }
        output.write_all(&buffer[..n])?;
    }
    output.sync_all()?;
    Ok(total)
}
pub fn tree_hash(root: &Path, cancel: &AtomicBool) -> Result<String> {
    fn walk(
        root: &Path,
        path: &Path,
        out: &mut Vec<std::path::PathBuf>,
        depth: usize,
    ) -> Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() || (!meta.is_dir() && !meta.is_file()) || depth > 32 {
            return Err(UpdateError::UnsafePath);
        }
        if out.len() >= 16384 {
            return Err(UpdateError::TooLarge);
        }
        if path != root {
            out.push(
                path.strip_prefix(root)
                    .map_err(|_| UpdateError::UnsafePath)?
                    .into(),
            );
        }
        if meta.is_dir() {
            for entry in fs::read_dir(path)? {
                walk(root, &entry?.path(), out, depth + 1)?;
            }
        }
        Ok(())
    }
    let mut files = vec![];
    walk(root, root, &mut files, 0)?;
    files.sort();
    let mut hash = Sha256::new();
    let mut total = 0u64;
    for relative in files {
        check_cancel(cancel)?;
        let path = root.join(&relative);
        let name = relative.to_str().ok_or(UpdateError::UnsafePath)?;
        if name.len() > 1024 {
            return Err(UpdateError::UnsafePath);
        }
        let meta = fs::symlink_metadata(&path)?;
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name.as_bytes());
        hash.update((meta.permissions().mode() & 0o777).to_be_bytes());
        if meta.is_file() {
            total = total.checked_add(meta.len()).ok_or(UpdateError::TooLarge)?;
            if total > MAX_EXPANDED_BYTES {
                return Err(UpdateError::TooLarge);
            }
            hash.update(b"file");
            hash.update(meta.len().to_be_bytes());
            hash.update(hash_file(&path, MAX_EXPANDED_BYTES, cancel)?.as_bytes());
        } else if meta.is_dir() {
            hash.update(b"directory");
        } else {
            return Err(UpdateError::UnsafePath);
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn extract_app(
    archive: &Path,
    directory: &Path,
    declared_bytes: u64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(open_regular(archive)?));
    let mut names = HashSet::new();
    let mut total = 0u64;
    let mut count = 0;
    for entry in tar
        .entries()
        .map_err(|_| UpdateError::InvalidManifest)?
        .raw(true)
    {
        check_cancel(cancel)?;
        count += 1;
        if count > 16384 {
            return Err(UpdateError::TooLarge);
        }
        let mut entry = entry.map_err(|_| UpdateError::InvalidManifest)?;
        let path = entry
            .path()
            .map_err(|_| UpdateError::UnsafePath)?
            .into_owned();
        if path.components().count() > 32
            || path.to_string_lossy().len() > 1024
            || path
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            || !path.starts_with("Jargon.app")
            || !names.insert(path.clone())
        {
            return Err(UpdateError::UnsafePath);
        }
        let ty = entry.header().entry_type();
        let destination = directory.join(&path);
        if ty.is_dir() {
            fs::create_dir_all(&destination)?;
            fs::set_permissions(&destination, fs::Permissions::from_mode(0o755))?;
            continue;
        }
        if !ty.is_file() {
            return Err(UpdateError::UnsafePath);
        }
        let size = entry
            .header()
            .size()
            .map_err(|_| UpdateError::InvalidManifest)?;
        total = total.checked_add(size).ok_or(UpdateError::TooLarge)?;
        if total > declared_bytes || total > MAX_EXPANDED_BYTES {
            return Err(UpdateError::TooLarge);
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        let executable = entry
            .header()
            .mode()
            .map_err(|_| UpdateError::InvalidManifest)?
            & 0o111
            != 0;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if executable { 0o755 } else { 0o644 })
            .open(destination)?;
        let written = std::io::copy(&mut entry, &mut file)?;
        if written != size {
            return Err(UpdateError::HashMismatch);
        }
        file.sync_all()?;
    }
    if total != declared_bytes || !directory.join("Jargon.app").is_dir() {
        return Err(UpdateError::HashMismatch);
    }
    File::open(directory)?.sync_all()?;
    Ok(())
}
