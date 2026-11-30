//! SQLCipher + Keychain native repository. Caller owns UI consent, filesystem
//! location, session snapshots and domain validation. No arbitrary SQL is exposed.
pub mod history;
mod keychain;
mod preferences;
pub use keychain::{KeyStore, KeychainStore, VaultKey};
pub use preferences::{
    AutoSend, ContextualSource, EnhancementLevel, Mode, Perspective, Preferences, ShortcutBehavior,
    StyleRule, DEFAULT_CONTEXTUAL_SHORTCUT, DEFAULT_DICTATION_SHORTCUT, DEFAULT_PROMPT_SHORTCUT,
    LEGACY_DICTATION_SHORTCUT, SHORTCUT_DEFAULTS_VERSION,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub type VaultResult<T> = Result<T, VaultError>;
pub const SCHEMA_VERSION: u32 = 2;
const MAX_DOCUMENT_BYTES: usize = 64 * 1024;
const MAX_STORE_BYTES: u64 = 32 * 1024 * 1024;
const MIGRATION_BACKUP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Errors deliberately omit SQL, preference values, document payloads and keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VaultError {
    MissingVault,
    AlreadyExists,
    MissingKey,
    InvalidKey,
    KeyAlreadyExists,
    KeychainLockedOrDenied,
    KeychainUnavailable(i32),
    UnsupportedPlatform,
    CipherUnavailable,
    CorruptOrWrongKey,
    FutureSchema(u32),
    UninitializedVault,
    InvalidInput,
    TooLarge,
    Busy,
    Cancelled,
    Conflict,
    RandomUnavailable,
    DiskFull,
    Io(std::io::ErrorKind),
    Database(i32),
    MigrationFailed,
    RestoreFailedOriginalPreserved(PathBuf),
}
impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Encrypted vault: {self:?}")
    }
}
impl std::error::Error for VaultError {}
impl From<std::io::Error> for VaultError {
    fn from(error: std::io::Error) -> Self {
        if error.raw_os_error() == Some(28) {
            Self::DiskFull
        } else {
            Self::Io(error.kind())
        }
    }
}
impl From<rusqlite::Error> for VaultError {
    fn from(error: rusqlite::Error) -> Self {
        match error {
            rusqlite::Error::SqliteFailure(code, _) => match code.code {
                rusqlite::ErrorCode::DiskFull => Self::DiskFull,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked => {
                    Self::Busy
                }
                rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase => {
                    Self::CorruptOrWrongKey
                }
                _ => Self::Database(code.extended_code),
            },
            _ => Self::CorruptOrWrongKey,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    Mapping,
    CodePhrase,
    ApprovedRule,
    CapabilityBinding,
    CapabilityDestination,
    CapabilityDescriptor,
    ConnectionProfile,
    RecognitionHint,
}
impl DocumentKind {
    fn name(self) -> &'static str {
        match self {
            Self::Mapping => "mapping",
            Self::CodePhrase => "code_phrase",
            Self::ApprovedRule => "approved_rule",
            Self::CapabilityBinding => "capability_binding",
            Self::CapabilityDestination => "capability_destination",
            Self::CapabilityDescriptor => "capability_descriptor",
            Self::ConnectionProfile => "connection_profile",
            Self::RecognitionHint => "recognition_hint",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredDocument {
    pub id: String,
    pub kind: DocumentKind,
    pub revision: u64,
    pub schema_version: u32,
    pub value: serde_json::Value,
}
#[derive(Debug, Clone)]
pub enum DocumentChange {
    /// None creates only; Some(n) requires the stored revision to equal n.
    Put {
        kind: DocumentKind,
        id: String,
        expected_revision: Option<u64>,
        schema_version: u32,
        value: serde_json::Value,
    },
    Delete {
        kind: DocumentKind,
        id: String,
        expected_revision: u64,
    },
}
/// Send, not Sync. Keep one owner or wrap in a native mutex; run blocking storage
/// calls off the UI thread. The sibling lock file prevents multiple process owners.
pub struct Vault {
    conn: Connection,
    key: VaultKey,
    path: PathBuf,
    _lock: VaultLock,
}
pub(crate) fn validate_id(id: &str) -> VaultResult<()> {
    Uuid::parse_str(id)
        .map(|_| ())
        .map_err(|_| VaultError::InvalidInput)
}
fn check_file(path: &Path) -> VaultResult<()> {
    let metadata = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            VaultError::MissingVault
        } else {
            e.into()
        }
    })?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(VaultError::InvalidInput);
    }
    if metadata.len() > MAX_STORE_BYTES * 4 {
        return Err(VaultError::TooLarge);
    }
    Ok(())
}
fn private_create(path: &Path) -> VaultResult<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            VaultError::AlreadyExists
        } else {
            e.into()
        }
    })
}
struct VaultLock(File);
impl Drop for VaultLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
fn lock(path: &Path) -> VaultResult<VaultLock> {
    if path.file_name().is_none() || !path.parent().is_some_and(Path::is_dir) {
        return Err(VaultError::InvalidInput);
    }
    let lock_path = path.with_extension("vault-lock");
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if fs::symlink_metadata(&lock_path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(VaultError::InvalidInput);
    }
    let file = options.open(lock_path)?;
    file.try_lock().map_err(|_| VaultError::Busy)?;
    Ok(VaultLock(file))
}
fn connect(path: &Path, key: &VaultKey) -> VaultResult<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    let cipher: String = conn
        .query_row("PRAGMA cipher_version", [], |row| row.get(0))
        .map_err(|_| VaultError::CipherUnavailable)?;
    if !cipher.starts_with("4.") {
        return Err(VaultError::CipherUnavailable);
    }
    let mut encoded = Zeroizing::new(String::with_capacity(67));
    encoded.push_str("x'");
    use std::fmt::Write;
    for byte in key.0.iter() {
        write!(&mut *encoded, "{byte:02x}").map_err(|_| VaultError::InvalidKey)?;
    }
    encoded.push('\'');
    conn.pragma_update(None, "key", &*encoded)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    conn.execute_batch("PRAGMA cipher_memory_security=ON; PRAGMA temp_store=MEMORY; PRAGMA secure_delete=ON; PRAGMA foreign_keys=ON;")?;
    // Access validates the key before any journal/schema writes occur.
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| {
        row.get::<_, u32>(0)
    })?;
    conn.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;")?;
    Ok(conn)
}
fn integrity(conn: &Connection) -> VaultResult<()> {
    let result: String = conn.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if result != "ok" {
        return Err(VaultError::CorruptOrWrongKey);
    }
    let mut statement = conn.prepare("PRAGMA cipher_integrity_check")?;
    let mut rows = statement.query([])?;
    if rows.next()?.is_some() {
        return Err(VaultError::CorruptOrWrongKey);
    }
    Ok(())
}
fn backup_connection(conn: &Connection, destination: &Path, key: &VaultKey) -> VaultResult<()> {
    let output = private_create(destination)?;
    let result = (|| {
        let mut target = connect(destination, key)?;
        let backup = rusqlite::backup::Backup::new(conn, &mut target)?;
        backup.run_to_completion(128, Duration::from_millis(1), None)?;
        drop(backup);
        integrity(&target)?;
        drop(target);
        output.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}
fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}
fn migration_backup_path(path: &Path, version: u32) -> VaultResult<PathBuf> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(VaultError::InvalidInput)?;
    Ok(path.with_file_name(format!(
        "{name}.pre-migration-v{version}-{}.sqlcipher",
        Uuid::new_v4()
    )))
}
fn managed_backups(path: &Path) -> VaultResult<Vec<PathBuf>> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(VaultError::InvalidInput)?;
    let prefix = format!("{name}.pre-migration-");
    let mut found = Vec::new();
    for entry in fs::read_dir(path.parent().ok_or(VaultError::InvalidInput)?)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(&prefix) && entry.file_type()?.is_file()
        {
            found.push(entry.path());
        }
    }
    Ok(found)
}
fn purge_managed_backups(path: &Path, expired_only: bool) -> VaultResult<()> {
    for backup in managed_backups(path)? {
        let expired = fs::metadata(&backup)?
            .modified()?
            .elapsed()
            .is_ok_and(|age| age >= MIGRATION_BACKUP_MAX_AGE);
        if !expired_only || expired {
            fs::remove_file(backup)?;
        }
    }
    Ok(())
}
struct RemoveStage(PathBuf);
impl Drop for RemoveStage {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
fn bound_migration_backups(path: &Path) -> VaultResult<()> {
    let mut snapshots = managed_backups(path)?;
    snapshots.sort_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok());
    let excess = snapshots.len().saturating_sub(3);
    for old in snapshots.into_iter().take(excess) {
        fs::remove_file(old)?;
    }
    Ok(())
}
const SCHEMA_ONE: &str = "CREATE TABLE preferences (singleton INTEGER PRIMARY KEY CHECK(singleton=1), value TEXT NOT NULL);";
const SCHEMA_TWO: &str = "CREATE TABLE documents (kind TEXT NOT NULL, id TEXT NOT NULL, revision INTEGER NOT NULL CHECK(revision>0), schema_version INTEGER NOT NULL CHECK(schema_version>0), value TEXT NOT NULL, PRIMARY KEY(kind,id));";
fn apply_migration(conn: &mut Connection, sql: &str, version: u32) -> VaultResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(sql)
        .map_err(|error| match VaultError::from(error) {
            VaultError::DiskFull => VaultError::DiskFull,
            _ => VaultError::MigrationFailed,
        })?;
    tx.pragma_update(None, "user_version", version)?;
    tx.commit()?;
    Ok(())
}
fn read_preferences(conn: &Connection) -> VaultResult<Preferences> {
    let json: String = conn.query_row(
        "SELECT value FROM preferences WHERE singleton=1",
        [],
        |row| row.get(0),
    )?;
    if json.len() > 512 * 1024 {
        return Err(VaultError::TooLarge);
    }
    let value = Preferences::from_saved(&json).map_err(|_| VaultError::CorruptOrWrongKey)?;
    value
        .validate()
        .map_err(|_| VaultError::CorruptOrWrongKey)?;
    Ok(value)
}
impl Vault {
    /// Explicit first-profile creation only. Existing files are never replaced.
    pub fn create_new(path: &Path, profile_id: &str, keys: &dyn KeyStore) -> VaultResult<Self> {
        validate_id(profile_id)?;
        let lock = lock(path)?;
        if path.try_exists()? {
            return Err(VaultError::AlreadyExists);
        }
        let key = match keys.load(profile_id)? {
            Some(key) => key,
            None => {
                let key = VaultKey::random()?;
                keys.insert(profile_id, &key)?;
                key
            }
        };
        let file = private_create(path)?;
        let mut conn = connect(path, &key)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(SCHEMA_ONE)?;
        tx.execute_batch(SCHEMA_TWO)?;
        let preferences =
            serde_json::to_string(&Preferences::default()).map_err(|_| VaultError::InvalidInput)?;
        tx.execute("INSERT INTO preferences VALUES(1,?1)", [preferences])?;
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        file.sync_all()?;
        Ok(Self {
            conn,
            key,
            path: path.to_path_buf(),
            _lock: lock,
        })
    }
    /// Existing vault only. Missing/locked keys, corruption and future schema
    /// preserve the source and return an actionable failure; no default replacement.
    pub fn open(path: &Path, profile_id: &str, keys: &dyn KeyStore) -> VaultResult<Self> {
        validate_id(profile_id)?;
        check_file(path)?;
        let lock = lock(path)?;
        let key = keys.load(profile_id)?.ok_or(VaultError::MissingKey)?;
        let mut conn = connect(path, &key)?;
        integrity(&conn)?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(VaultError::FutureSchema(version));
        }
        if version == 0 {
            return Err(VaultError::UninitializedVault);
        }
        purge_managed_backups(path, true)?;
        if version < SCHEMA_VERSION {
            let backup = migration_backup_path(path, version)?;
            backup_connection(&conn, &backup, &key)?;
            bound_migration_backups(path)?;
            apply_migration(&mut conn, SCHEMA_TWO, SCHEMA_VERSION)?;
        }
        let vault = Self {
            conn,
            key,
            path: path.to_path_buf(),
            _lock: lock,
        };
        vault.preferences()?;
        purge_managed_backups(path, true)?;
        Ok(vault)
    }
    /// Invoke on a native maintenance tick as well as open; no content is returned.
    pub fn purge_expired_backups(&self) -> VaultResult<()> {
        purge_managed_backups(&self.path, true)
    }
    pub fn cipher_version(&self) -> VaultResult<String> {
        self.conn
            .query_row("PRAGMA cipher_version", [], |row| row.get(0))
            .map_err(Into::into)
    }
    pub fn preferences(&self) -> VaultResult<Preferences> {
        read_preferences(&self.conn)
    }
    /// Only explicit native-approved preference changes should call this method.
    pub fn save_preferences(&mut self, preferences: &Preferences) -> VaultResult<()> {
        preferences.validate()?;
        let json = serde_json::to_string(preferences).map_err(|_| VaultError::InvalidInput)?;
        // Removing a rule or disabling retention must not leave its old settings
        // in an automatically retained migration snapshot.
        purge_managed_backups(&self.path, false)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE preferences SET value=?1 WHERE singleton=1", [json])? != 1 {
            return Err(VaultError::CorruptOrWrongKey);
        }
        tx.commit()?;
        Ok(())
    }
    pub fn reset_preferences(&mut self, confirmed: bool) -> VaultResult<()> {
        if !confirmed {
            return Err(VaultError::Cancelled);
        }
        self.save_preferences(&Preferences::default())
    }
    pub fn get_document(
        &self,
        kind: DocumentKind,
        id: &str,
    ) -> VaultResult<Option<StoredDocument>> {
        validate_id(id)?;
        let stored: Option<(i64, u32, String)> = self
            .conn
            .query_row(
                "SELECT revision,schema_version,value FROM documents WHERE kind=?1 AND id=?2",
                params![kind.name(), id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        stored
            .map(|(revision, schema_version, json)| {
                if json.len() > MAX_DOCUMENT_BYTES || revision <= 0 {
                    return Err(VaultError::TooLarge);
                }
                let value =
                    serde_json::from_str(&json).map_err(|_| VaultError::CorruptOrWrongKey)?;
                Ok(StoredDocument {
                    id: id.to_string(),
                    kind,
                    revision: revision as u64,
                    schema_version,
                    value,
                })
            })
            .transpose()
    }
    pub fn list_documents(
        &self,
        kind: DocumentKind,
        limit: u32,
        offset: u32,
    ) -> VaultResult<Vec<StoredDocument>> {
        if !(1..=500).contains(&limit) || offset > 10_000 {
            return Err(VaultError::InvalidInput);
        }
        let mut statement = self
            .conn
            .prepare("SELECT id FROM documents WHERE kind=?1 ORDER BY id LIMIT ?2 OFFSET ?3")?;
        let ids = statement
            .query_map(params![kind.name(), limit, offset], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        ids.iter()
            .map(|id| {
                self.get_document(kind, id)?
                    .ok_or(VaultError::CorruptOrWrongKey)
            })
            .collect()
    }
    /// Atomic bounded compare-and-swap batch. No history/audio/image namespace is
    /// admitted here; those retention-sensitive repositories require their own gate.
    pub fn apply_documents(&mut self, changes: &[DocumentChange]) -> VaultResult<()> {
        if changes.is_empty() || changes.len() > 4_001 {
            return Err(VaultError::InvalidInput);
        }
        let mut seen = std::collections::HashSet::new();
        let mut batch_bytes = 0usize;
        for change in changes {
            let (kind, id) = match change {
                DocumentChange::Put {
                    kind,
                    id,
                    expected_revision,
                    schema_version,
                    value,
                } => {
                    let bytes = serde_json::to_vec(value)
                        .map_err(|_| VaultError::InvalidInput)?
                        .len();
                    batch_bytes = batch_bytes
                        .checked_add(bytes)
                        .ok_or(VaultError::InvalidInput)?;
                    if batch_bytes > 16 * 1024 * 1024
                        || *schema_version == 0
                        || expected_revision.is_some_and(|r| r == 0 || r >= i64::MAX as u64)
                        || !value.is_object()
                        || bytes > MAX_DOCUMENT_BYTES
                    {
                        return Err(VaultError::InvalidInput);
                    }
                    (kind, id)
                }
                DocumentChange::Delete {
                    kind,
                    id,
                    expected_revision,
                } => {
                    if *expected_revision == 0 || *expected_revision >= i64::MAX as u64 {
                        return Err(VaultError::InvalidInput);
                    }
                    (kind, id)
                }
            };
            validate_id(id)?;
            if !seen.insert((kind.name(), id)) {
                return Err(VaultError::InvalidInput);
            }
        }
        purge_managed_backups(&self.path, false)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for change in changes {
            match change {
                DocumentChange::Put {
                    kind,
                    id,
                    expected_revision,
                    schema_version,
                    value,
                } => {
                    let current: Option<i64> = tx
                        .query_row(
                            "SELECT revision FROM documents WHERE kind=?1 AND id=?2",
                            params![kind.name(), id],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if current != expected_revision.map(|r| r as i64) {
                        return Err(VaultError::Conflict);
                    }
                    let revision = current.unwrap_or(0) + 1;
                    let json =
                        serde_json::to_string(value).map_err(|_| VaultError::InvalidInput)?;
                    tx.execute("INSERT INTO documents(kind,id,revision,schema_version,value) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(kind,id) DO UPDATE SET revision=excluded.revision,schema_version=excluded.schema_version,value=excluded.value",
                        params![kind.name(), id, revision, schema_version, json])?;
                }
                DocumentChange::Delete {
                    kind,
                    id,
                    expected_revision,
                } => {
                    if tx.execute(
                        "DELETE FROM documents WHERE kind=?1 AND id=?2 AND revision=?3",
                        params![kind.name(), id, *expected_revision as i64],
                    )? != 1
                    {
                        return Err(VaultError::Conflict);
                    }
                }
            }
        }
        let (bytes, count): (i64, i64) = tx.query_row(
            "SELECT COALESCE(SUM(length(CAST(value AS BLOB))),0),count(*) FROM documents",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if bytes > MAX_STORE_BYTES as i64 || count > 10_000 {
            return Err(VaultError::TooLarge);
        }
        tx.commit()?;
        Ok(())
    }
    /// Creates a consistent, equally encrypted snapshot without overwriting files.
    /// Caller owns explicit export consent, destination and external-copy retention.
    pub fn backup(&self, destination: &Path) -> VaultResult<()> {
        backup_connection(&self.conn, destination, &self.key)
    }
    /// Validate the candidate before preserving/replacing the original. The current
    /// Vault must be dropped first. Returned path identifies the retained original.
    pub fn restore(
        backup: &Path,
        path: &Path,
        profile_id: &str,
        keys: &dyn KeyStore,
        confirmed: bool,
    ) -> VaultResult<Option<PathBuf>> {
        if !confirmed {
            return Err(VaultError::Cancelled);
        }
        validate_id(profile_id)?;
        check_file(backup)?;
        let _lock = lock(path)?;
        let key = keys.load(profile_id)?.ok_or(VaultError::MissingKey)?;
        let source = connect(backup, &key)?;
        integrity(&source)?;
        let version: u32 = source.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(VaultError::FutureSchema(version));
        }
        if version == 0 {
            return Err(VaultError::UninitializedVault);
        }
        let stage = path.with_extension(format!("restore-{}", Uuid::new_v4()));
        backup_connection(&source, &stage, &key)?;
        let _stage_cleanup = RemoveStage(stage.clone());
        drop(source);
        let stage_result = (|| {
            let mut candidate = connect(&stage, &key)?;
            if version < SCHEMA_VERSION {
                apply_migration(&mut candidate, SCHEMA_TWO, SCHEMA_VERSION)?;
            }
            read_preferences(&candidate)?;
            integrity(&candidate)?;
            Ok::<(), VaultError>(())
        })();
        if let Err(error) = stage_result {
            let _ = fs::remove_file(&stage);
            return Err(error);
        }
        let mut moved = Vec::new();
        let preserved = if path.try_exists()? {
            check_file(path)?;
            let preserved = path.with_extension(format!("before-restore-{}", Uuid::new_v4()));
            let mut files = vec![(path.to_path_buf(), preserved.clone())];
            for suffix in ["-journal", "-wal", "-shm"] {
                let source = sidecar(path, suffix);
                if fs::symlink_metadata(&source).is_ok() {
                    check_file(&source)?;
                    files.push((source, sidecar(&preserved, suffix)));
                }
            }
            for (source, destination) in files {
                if fs::rename(&source, &destination).is_err() {
                    for (from, to) in moved.iter().rev() {
                        let _ = fs::rename(to, from);
                    }
                    let _ = fs::remove_file(&stage);
                    let location = if path.exists() {
                        path.to_path_buf()
                    } else {
                        preserved
                    };
                    return Err(VaultError::RestoreFailedOriginalPreserved(location));
                }
                moved.push((source, destination));
            }
            Some(preserved)
        } else {
            // Never let an orphan rollback/WAL file attach to the replacement.
            if ["-journal", "-wal", "-shm"]
                .iter()
                .any(|suffix| sidecar(path, suffix).exists())
            {
                let _ = fs::remove_file(&stage);
                return Err(VaultError::CorruptOrWrongKey);
            }
            None
        };
        if fs::rename(&stage, path).is_err() {
            let _ = fs::remove_file(&stage);
            for (from, to) in moved.iter().rev() {
                let _ = fs::rename(to, from);
            }
            if let Some(original) = &preserved {
                let location = if path.exists() {
                    path.to_path_buf()
                } else {
                    original.clone()
                };
                return Err(VaultError::RestoreFailedOriginalPreserved(location));
            }
            return Err(VaultError::Io(std::io::ErrorKind::Other));
        }
        File::open(path.parent().ok_or(VaultError::InvalidInput)?)?.sync_all()?;
        Ok(preserved)
    }
}

#[cfg(test)]
mod tests;
