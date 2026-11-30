//! Optional encrypted text history. No automatic context, restore or device effect API.
use crate::{
    backup_connection, check_file, connect, integrity, lock, private_create, validate_id, KeyStore,
    VaultError, VaultKey, VaultLock,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use ts_rs::TS;
use uuid::Uuid;

const DAY_MS: u64 = 86_400_000;
const MAX_AGE_MS: u64 = 30 * DAY_MS;
const MAX_TEXT: usize = 64 * 1024;
const MAX_ROWS: u32 = 1000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TOMBSTONES: u32 = 10_000;
// JSON/TypeScript wire integers remain exactly representable in JavaScript.
const MAX_WIRE: u64 = (1_u64 << 53) - 1;
const MAX_CLOCK: u64 = MAX_WIRE - MAX_AGE_MS;
pub const HISTORY_SCHEMA_VERSION: u32 = 2;
const SCHEMA: u32 = HISTORY_SCHEMA_VERSION;
const APPLICATION_ID: i64 = 0x4a484953;
pub type HistoryResult<T> = Result<T, HistoryError>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryError {
    Vault(VaultError),
    Disabled,
    InvalidInput,
    TooLarge,
    StaleGeneration,
    NotFound,
    Expired,
    ClockRollback,
    ClockUnavailable,
    AlreadyDeleted,
    SourceConflict,
    AuthorizationRejected,
}
impl From<VaultError> for HistoryError {
    fn from(value: VaultError) -> Self {
        Self::Vault(value)
    }
}
impl From<rusqlite::Error> for HistoryError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Vault(value.into())
    }
}
impl From<std::io::Error> for HistoryError {
    fn from(value: std::io::Error) -> Self {
        Self::Vault(value.into())
    }
}
impl std::fmt::Display for HistoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Encrypted history: {self:?}")
    }
}
impl std::error::Error for HistoryError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRetention {
    OneDay,
    #[default]
    SevenDays,
    ThirtyDays,
}
impl HistoryRetention {
    pub fn days(self) -> u8 {
        match self {
            Self::OneDay => 1,
            Self::SevenDays => 7,
            Self::ThirtyDays => 30,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryPolicy {
    pub enabled: bool,
    pub retention: HistoryRetention,
    pub organization_max_age_ms: Option<u64>,
}
impl HistoryPolicy {
    fn age(self) -> HistoryResult<u64> {
        if self.organization_max_age_ms == Some(0) {
            return Err(HistoryError::InvalidInput);
        }
        Ok((u64::from(self.retention.days()) * DAY_MS)
            .min(self.organization_max_age_ms.unwrap_or(MAX_AGE_MS)))
    }
}
#[derive(Debug, Clone, Copy)]
pub struct HistoryClockSample {
    pub wall_ms: u64,
    pub monotonic_ms: u64,
}
pub trait HistoryClock {
    fn sample(&self) -> HistoryResult<HistoryClockSample>;
}
pub struct SystemHistoryClock {
    started: Instant,
}
impl Default for SystemHistoryClock {
    fn default() -> Self {
        Self {
            started: Instant::now(),
        }
    }
}
impl HistoryClock for SystemHistoryClock {
    fn sample(&self) -> HistoryResult<HistoryClockSample> {
        Ok(HistoryClockSample {
            wall_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| HistoryError::ClockUnavailable)?
                .as_millis()
                .try_into()
                .map_err(|_| HistoryError::ClockUnavailable)?,
            monotonic_ms: self
                .started
                .elapsed()
                .as_millis()
                .try_into()
                .map_err(|_| HistoryError::ClockUnavailable)?,
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct HistoryRevisionIdentity {
    pub session_id: String,
    pub generation: u32,
    pub revision_id: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistorySource {
    CapturedSpeech,
    SelectedCodePhrase,
    RestoredHistory,
    // Text the user selected in another app and sent to Auto Prompt.
    Selection,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRevisionKind {
    Original,
    Mapped,
    Proposed,
    UserEdit,
    Cleaned,
    ContextChanged,
    ExactExpansion,
    Restored,
}
/// Root constructs this only from an eligible selected completed native revision.
/// Deliberately no Deserialize/Debug: renderer payloads and logs are not authority.
pub struct CompletedHistoryRevision {
    pub identity: HistoryRevisionIdentity,
    pub source: HistorySource,
    pub revision_kind: HistoryRevisionKind,
    pub source_revision: Option<HistoryRevisionIdentity>,
    pub restored_from_history_id: Option<String>,
    pub completed_at_ms: u64,
    /// The model request that produced this text carried a window screenshot.
    pub screenshot: bool,
    pub text: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct HistorySummary {
    pub id: String,
    pub identity: HistoryRevisionIdentity,
    pub source: HistorySource,
    pub revision_kind: HistoryRevisionKind,
    pub source_revision: Option<HistoryRevisionIdentity>,
    pub restored_from_history_id: Option<String>,
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub completed_at_ms: u64,
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub expires_at_ms: u64,
    /// The model request that produced this text carried a window screenshot. Records saved
    /// before this was recorded read as false.
    #[serde(default)]
    pub screenshot: bool,
}
/// One row of the history list: the summary plus a short first-line preview.
/// Built at list time from the decrypted record (never stored separately), and
/// only when history is enabled, so deletion, expiry, lock and quit remove it
/// with the record itself.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema, TS)]
pub struct HistoryListEntry {
    pub summary: HistorySummary,
    pub snippet: String,
}
/// Maximum characters (not bytes) in a list snippet, before the ellipsis.
pub const SNIPPET_CHARS: usize = 80;
/// First non-empty line, whitespace collapsed, cut to `SNIPPET_CHARS`.
pub fn snippet(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= SNIPPET_CHARS {
        return collapsed;
    }
    let cut: String = collapsed.chars().take(SNIPPET_CHARS).collect();
    format!("{}…", cut.trim_end())
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct HistoryRecord {
    pub summary: HistorySummary,
    pub text: String,
}
#[derive(Debug, Clone, Serialize, JsonSchema, TS)]
pub struct HistoryStatus {
    pub enabled: bool,
    pub retention: HistoryRetention,
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub effective_max_age_ms: u64,
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub generation: u64,
    pub count: u32,
    pub clock_rollback: bool,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct HistoryPage {
    pub status: HistoryStatus,
    pub entries: Vec<HistoryListEntry>,
    pub next_offset: Option<u32>,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct HistoryExport {
    pub schema_version: u8,
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub exported_at_ms: u64,
    pub records: Vec<HistoryRecord>,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct RestoredHistoryDraft {
    pub text: String,
    pub history_id: String,
    pub source_revision: HistoryRevisionIdentity,
    pub source_kind: HistoryRevisionKind,
}
struct Meta {
    generation: u64,
    high_wall: u64,
    effective: u64,
    cutoff: u64,
    enabled: bool,
    age: u64,
    blocked: bool,
}
/// One native worker owns this handle. It has no content Debug or automatic backup/restore method.
pub struct HistoryStore {
    conn: Connection,
    key: VaultKey,
    _lock: VaultLock,
    policy: HistoryPolicy,
    last_monotonic: u64,
}
const SCHEMA_ONE:&str="
CREATE TABLE history_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),generation INTEGER NOT NULL,high_wall INTEGER NOT NULL,effective INTEGER NOT NULL,cutoff INTEGER NOT NULL,enabled INTEGER NOT NULL,age INTEGER NOT NULL,blocked INTEGER NOT NULL);
CREATE TABLE history_entries(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,generation INTEGER NOT NULL,revision_id INTEGER NOT NULL,completed INTEGER NOT NULL,expires INTEGER NOT NULL,text_bytes INTEGER NOT NULL,value TEXT NOT NULL,UNIQUE(session_id,generation,revision_id));
CREATE INDEX history_expiry ON history_entries(expires);
CREATE INDEX history_completed ON history_entries(completed DESC,id);
";
const SCHEMA_TWO:&str="CREATE TABLE history_tombstones(session_id TEXT NOT NULL,generation INTEGER NOT NULL,revision_id INTEGER NOT NULL,completed INTEGER NOT NULL,PRIMARY KEY(session_id,generation,revision_id));";
fn authorize_save<F: FnOnce() -> bool>(authorize: F) -> HistoryResult<()> {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(authorize)).unwrap_or(false) {
        Ok(())
    } else {
        Err(HistoryError::AuthorizationRejected)
    }
}
fn db_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    value
        .try_into()
        .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}
fn sql(value: u64) -> HistoryResult<i64> {
    value.try_into().map_err(|_| HistoryError::InvalidInput)
}
fn read_meta(conn: &Connection) -> HistoryResult<Meta> {
    let meta=conn.query_row("SELECT generation,high_wall,effective,cutoff,enabled,age,blocked FROM history_meta WHERE singleton=1",[],|row|Ok(Meta{generation:db_u64(row,0)?,high_wall:db_u64(row,1)?,effective:db_u64(row,2)?,cutoff:db_u64(row,3)?,enabled:row.get(4)?,age:db_u64(row,5)?,blocked:row.get(6)?}))?;
    if meta.generation == 0
        || meta.generation > MAX_WIRE
        || meta.high_wall > MAX_CLOCK
        || meta.effective > MAX_CLOCK
        || meta.cutoff > MAX_CLOCK
        || meta.age == 0
        || meta.age > MAX_AGE_MS
    {
        return Err(HistoryError::Vault(VaultError::CorruptOrWrongKey));
    }
    Ok(meta)
}
fn advance(value: u64) -> HistoryResult<u64> {
    value
        .checked_add(1)
        .filter(|v| *v <= MAX_WIRE)
        .ok_or(HistoryError::TooLarge)
}
fn valid_identity(identity: &HistoryRevisionIdentity) -> HistoryResult<()> {
    validate_id(&identity.session_id)?;
    if identity.revision_id == 0 {
        return Err(HistoryError::InvalidInput);
    }
    Ok(())
}
fn validate_revision(revision: &CompletedHistoryRevision) -> HistoryResult<()> {
    valid_identity(&revision.identity)?;
    if revision.text.is_empty()
        || revision.text.len() > MAX_TEXT
        || revision.text.contains('\0')
        || revision.completed_at_ms == 0
        || revision.completed_at_ms > MAX_CLOCK
    {
        return Err(HistoryError::InvalidInput);
    }
    if let Some(source) = &revision.source_revision {
        valid_identity(source)?;
        if source == &revision.identity {
            return Err(HistoryError::InvalidInput);
        }
    }
    if let Some(id) = &revision.restored_from_history_id {
        validate_id(id)?;
    }
    let valid = match revision.revision_kind {
        HistoryRevisionKind::Original => {
            matches!(
                revision.source,
                HistorySource::CapturedSpeech | HistorySource::Selection
            ) && revision.source_revision.is_none()
                && revision.restored_from_history_id.is_none()
        }
        HistoryRevisionKind::ExactExpansion => {
            ((revision.source == HistorySource::SelectedCodePhrase
                && revision.source_revision.is_none())
                || (revision.source == HistorySource::CapturedSpeech
                    && revision.source_revision.is_some()))
                && revision.restored_from_history_id.is_none()
        }
        HistoryRevisionKind::Restored => {
            revision.source == HistorySource::RestoredHistory
                && revision.source_revision.is_some()
                && revision.restored_from_history_id.is_some()
        }
        HistoryRevisionKind::Mapped
        | HistoryRevisionKind::Proposed
        | HistoryRevisionKind::UserEdit
        | HistoryRevisionKind::Cleaned
        | HistoryRevisionKind::ContextChanged => revision.source_revision.is_some(),
    };
    if !valid {
        return Err(HistoryError::InvalidInput);
    }
    Ok(())
}
fn decode(value: String, expires: u64) -> HistoryResult<HistoryRecord> {
    if value.len() > MAX_TEXT * 6 + 4096 {
        return Err(HistoryError::TooLarge);
    }
    let mut record: HistoryRecord = serde_json::from_str(&value)
        .map_err(|_| HistoryError::Vault(VaultError::CorruptOrWrongKey))?;
    if record.summary.completed_at_ms > MAX_CLOCK || expires > MAX_WIRE {
        return Err(HistoryError::Vault(VaultError::CorruptOrWrongKey));
    }
    record.summary.expires_at_ms = expires;
    Ok(record)
}
fn record_by_id(conn: &Connection, id: &str) -> HistoryResult<HistoryRecord> {
    validate_id(id)?;
    let row: Option<(String, u64)> = conn
        .query_row(
            "SELECT value,expires FROM history_entries WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, db_u64(row, 1)?)),
        )
        .optional()?;
    row.map(|(value, expiry)| decode(value, expiry))
        .transpose()?
        .ok_or(HistoryError::NotFound)
}
impl HistoryStore {
    /// Explicit native updater checkpoint: consistent encrypted snapshot, never overwrites.
    /// Holds this store's lock. The caller must close all handles before replacing any store.
    pub fn backup(&self, destination: &Path) -> HistoryResult<()> {
        backup_connection(&self.conn, destination, &self.key)?;
        Ok(())
    }
    pub fn schema_version(&self) -> HistoryResult<u32> {
        Ok(self
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    /// Disabled + absent creates nothing. Uses an existing Keychain key; never creates/replaces one.
    pub fn open(
        path: &Path,
        profile_id: &str,
        keys: &dyn KeyStore,
        policy: HistoryPolicy,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<Option<Self>> {
        validate_id(profile_id)?;
        let age = policy.age()?;
        let exists = path.try_exists()?;
        if !exists && !policy.enabled {
            return Ok(None);
        }
        if exists {
            check_file(path)?;
        }
        let key = keys.load(profile_id)?.ok_or(VaultError::MissingKey)?;
        let file_lock = lock(path)?;
        let now = clock.sample()?;
        if now.wall_ms > MAX_CLOCK {
            return Err(HistoryError::ClockUnavailable);
        }
        let created = if exists {
            None
        } else {
            Some(private_create(path)?)
        };
        let mut conn = connect(path, &key)?;
        if !exists {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA_ONE)?;
            tx.execute_batch(SCHEMA_TWO)?;
            tx.execute(
                "INSERT INTO history_meta VALUES(1,1,?1,?1,0,?2,?3,0)",
                params![sql(now.wall_ms)?, policy.enabled, sql(age)?],
            )?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", SCHEMA)?;
            tx.commit()?;
            if let Some(file) = created {
                file.sync_all()?;
            }
        } else {
            integrity(&conn)?;
            let application: i64 =
                conn.pragma_query_value(None, "application_id", |row| row.get(0))?;
            if application != APPLICATION_ID {
                return Err(HistoryError::Vault(VaultError::InvalidInput));
            }
            let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
            if version > SCHEMA {
                return Err(HistoryError::Vault(VaultError::FutureSchema(version)));
            }
            if version == 0 {
                return Err(HistoryError::Vault(VaultError::UninitializedVault));
            }
            if version == 1 {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute_batch(SCHEMA_TWO)
                    .map_err(|_| HistoryError::Vault(VaultError::MigrationFailed))?;
                tx.pragma_update(None, "user_version", SCHEMA)?;
                tx.commit()?;
            }
        }
        let mut store = Self {
            conn,
            key,
            _lock: file_lock,
            policy,
            last_monotonic: now.monotonic_ms,
        };
        store.maintain(policy, clock)?;
        Ok(Some(store))
    }
    /// Invoke at startup/timer/current-policy changes. Every read/export also performs maintenance.
    pub fn maintain(
        &mut self,
        policy: HistoryPolicy,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryStatus> {
        let age = policy.age()?;
        let now = clock.sample()?;
        if now.wall_ms > MAX_CLOCK || now.monotonic_ms < self.last_monotonic {
            return Err(HistoryError::ClockUnavailable);
        }
        let elapsed = now.monotonic_ms - self.last_monotonic;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old = read_meta(&tx)?;
        let effective = old
            .effective
            .checked_add(elapsed)
            .filter(|n| *n <= MAX_CLOCK)
            .ok_or(HistoryError::ClockUnavailable)?
            .max(now.wall_ms);
        let blocked = now.wall_ms < old.high_wall;
        let high_wall = old.high_wall.max(now.wall_ms);
        let mut changed = old.enabled != policy.enabled || old.age != age || old.blocked != blocked;
        let mut cutoff = old.cutoff;
        if !policy.enabled || blocked {
            let removed = tx.execute("DELETE FROM history_entries", [])?;
            tx.execute("DELETE FROM history_tombstones", [])?;
            if removed > 0 || old.enabled != policy.enabled || blocked && !old.blocked {
                cutoff = cutoff.max(effective);
                changed = true;
            }
        } else {
            let shortened=tx.execute("UPDATE history_entries SET expires=MIN(expires,completed+?1) WHERE expires>completed+?1",[sql(age)?])?;
            tx.execute("INSERT OR IGNORE INTO history_tombstones SELECT session_id,generation,revision_id,completed FROM history_entries WHERE expires<=?1 AND completed>?2",params![sql(effective)?,sql(effective.saturating_sub(MAX_AGE_MS))?])?;
            let removed = tx.execute(
                "DELETE FROM history_entries WHERE expires<=?1",
                [sql(effective)?],
            )?;
            tx.execute(
                "DELETE FROM history_tombstones WHERE completed<=?1",
                [sql(effective.saturating_sub(MAX_AGE_MS))?],
            )?;
            changed |= shortened > 0 || removed > 0;
        }
        let generation = if changed {
            advance(old.generation)?
        } else {
            old.generation
        };
        tx.execute("UPDATE history_meta SET generation=?1,high_wall=?2,effective=?3,cutoff=?4,enabled=?5,age=?6,blocked=?7 WHERE singleton=1",params![sql(generation)?,sql(high_wall)?,sql(effective)?,sql(cutoff)?,policy.enabled,sql(age)?,blocked])?;
        let count: u32 =
            tx.query_row("SELECT count(*) FROM history_entries", [], |row| row.get(0))?;
        tx.commit()?;
        self.last_monotonic = now.monotonic_ms;
        self.policy = policy;
        Ok(HistoryStatus {
            enabled: policy.enabled,
            retention: policy.retention,
            effective_max_age_ms: age,
            generation,
            count,
            clock_rollback: blocked,
        })
    }
    fn ready(
        &mut self,
        expected: Option<u64>,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryStatus> {
        let status = self.maintain(self.policy, clock)?;
        if !status.enabled {
            return Err(HistoryError::Disabled);
        }
        if status.clock_rollback {
            return Err(HistoryError::ClockRollback);
        }
        if expected.is_some_and(|value| value != status.generation) {
            return Err(HistoryError::StaleGeneration);
        }
        Ok(status)
    }
    pub fn save_completed<F: FnOnce() -> bool>(
        &mut self,
        revision: &CompletedHistoryRevision,
        expected_generation: u64,
        clock: &dyn HistoryClock,
        authorize: F,
    ) -> HistoryResult<HistoryRecord> {
        validate_revision(revision)?;
        self.ready(Some(expected_generation), clock)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let meta = read_meta(&tx)?;
        if revision.completed_at_ms > meta.high_wall {
            return Err(HistoryError::InvalidInput);
        }
        if revision.completed_at_ms <= meta.cutoff {
            return Err(HistoryError::AlreadyDeleted);
        }
        let expiry = revision
            .completed_at_ms
            .checked_add(meta.age)
            .ok_or(HistoryError::InvalidInput)?;
        if expiry <= meta.effective {
            return Err(HistoryError::Expired);
        }
        let identity = &revision.identity;
        let deleted:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM history_tombstones WHERE session_id=?1 AND generation=?2 AND revision_id=?3)",params![identity.session_id,identity.generation,identity.revision_id],|row|row.get(0))?;
        if deleted {
            return Err(HistoryError::AlreadyDeleted);
        }
        let existing:Option<(String,u64)>=tx.query_row("SELECT value,expires FROM history_entries WHERE session_id=?1 AND generation=?2 AND revision_id=?3",params![identity.session_id,identity.generation,identity.revision_id],|row|Ok((row.get(0)?,db_u64(row,1)?))).optional()?;
        if let Some((value, expiry)) = existing {
            let record = decode(value, expiry)?;
            if record.text != revision.text
                || record.summary.source != revision.source
                || record.summary.revision_kind != revision.revision_kind
                || record.summary.source_revision != revision.source_revision
                || record.summary.restored_from_history_id != revision.restored_from_history_id
                || record.summary.completed_at_ms != revision.completed_at_ms
                || record.summary.screenshot != revision.screenshot
            {
                return Err(HistoryError::SourceConflict);
            }
            authorize_save(authorize)?;
            return Ok(record);
        }
        let (count, bytes): (u32, u64) = tx.query_row(
            "SELECT count(*),COALESCE(sum(text_bytes),0) FROM history_entries",
            [],
            |row| Ok((row.get(0)?, db_u64(row, 1)?)),
        )?;
        let tombstones: u32 =
            tx.query_row("SELECT count(*) FROM history_tombstones", [], |row| {
                row.get(0)
            })?;
        if count >= MAX_ROWS
            || bytes + revision.text.len() as u64 > MAX_BYTES
            || count.saturating_add(tombstones) >= MAX_TOMBSTONES
        {
            return Err(HistoryError::TooLarge);
        }
        let record = HistoryRecord {
            summary: HistorySummary {
                id: Uuid::new_v4().to_string(),
                identity: identity.clone(),
                source: revision.source,
                revision_kind: revision.revision_kind,
                source_revision: revision.source_revision.clone(),
                restored_from_history_id: revision.restored_from_history_id.clone(),
                completed_at_ms: revision.completed_at_ms,
                expires_at_ms: expiry,
                screenshot: revision.screenshot,
            },
            text: revision.text.clone(),
        };
        let json = serde_json::to_string(&record).map_err(|_| HistoryError::InvalidInput)?;
        // Host final authorization is the save linearization point, immediately before INSERT.
        authorize_save(authorize)?;
        tx.execute(
            "INSERT INTO history_entries VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                record.summary.id,
                identity.session_id,
                identity.generation,
                identity.revision_id,
                sql(revision.completed_at_ms)?,
                sql(expiry)?,
                revision.text.len() as i64,
                json
            ],
        )?;
        tx.execute(
            "UPDATE history_meta SET generation=?1 WHERE singleton=1",
            [sql(advance(meta.generation)?)?],
        )?;
        tx.commit()?;
        Ok(record)
    }
    pub fn list(
        &mut self,
        offset: u32,
        limit: u32,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryPage> {
        if limit == 0 || limit > 100 || offset > MAX_ROWS {
            return Err(HistoryError::InvalidInput);
        }
        let status = self.maintain(self.policy, clock)?;
        if !status.enabled || status.clock_rollback {
            return Ok(HistoryPage {
                status,
                entries: vec![],
                next_offset: None,
            });
        }
        let mut stmt=self.conn.prepare("SELECT value,expires FROM history_entries ORDER BY completed DESC,id LIMIT ?1 OFFSET ?2")?;
        let rows = stmt.query_map(params![limit, offset], |row| {
            Ok((row.get::<_, String>(0)?, db_u64(row, 1)?))
        })?;
        let entries = rows
            .map(|row| {
                let (value, expiry) = row?;
                let record = decode(value, expiry)?;
                Ok(HistoryListEntry {
                    snippet: snippet(&record.text),
                    summary: record.summary,
                })
            })
            .collect::<HistoryResult<Vec<_>>>()?;
        let next = offset + entries.len() as u32;
        let next_offset = if next < status.count {
            Some(next)
        } else {
            None
        };
        Ok(HistoryPage {
            status,
            entries,
            next_offset,
        })
    }
    pub fn read(
        &mut self,
        id: &str,
        expected_generation: u64,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryRecord> {
        self.ready(Some(expected_generation), clock)?;
        record_by_id(&self.conn, id)
    }
    pub fn delete(
        &mut self,
        id: &str,
        expected_generation: u64,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryStatus> {
        self.ready(Some(expected_generation), clock)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let record = record_by_id(&tx, id)?;
        let meta = read_meta(&tx)?;
        let identity = &record.summary.identity;
        tx.execute(
            "INSERT OR IGNORE INTO history_tombstones VALUES(?1,?2,?3,?4)",
            params![
                identity.session_id,
                identity.generation,
                identity.revision_id,
                sql(record.summary.completed_at_ms)?
            ],
        )?;
        tx.execute("DELETE FROM history_entries WHERE id=?1", [id])?;
        tx.execute(
            "UPDATE history_meta SET generation=?1 WHERE singleton=1",
            [sql(advance(meta.generation)?)?],
        )?;
        tx.commit()?;
        self.maintain(self.policy, clock)
    }
    pub fn delete_all(
        &mut self,
        expected_generation: u64,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryStatus> {
        let status = self.maintain(self.policy, clock)?;
        if status.generation != expected_generation {
            return Err(HistoryError::StaleGeneration);
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let meta = read_meta(&tx)?;
        tx.execute("DELETE FROM history_entries", [])?;
        tx.execute("DELETE FROM history_tombstones", [])?;
        tx.execute(
            "UPDATE history_meta SET generation=?1,cutoff=MAX(cutoff,effective) WHERE singleton=1",
            [sql(advance(meta.generation)?)?],
        )?;
        tx.commit()?;
        self.maintain(self.policy, clock)
    }
    /// Root calls on lock/sleep/dismiss of history review; retained rows keep their TTL.
    /// Also clear already returned renderer/export text under the root privacy epoch.
    pub fn invalidate_views(&mut self, clock: &dyn HistoryClock) -> HistoryResult<HistoryStatus> {
        self.maintain(self.policy, clock)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let meta = read_meta(&tx)?;
        tx.execute(
            "UPDATE history_meta SET generation=?1 WHERE singleton=1",
            [sql(advance(meta.generation)?)?],
        )?;
        tx.commit()?;
        self.maintain(self.policy, clock)
    }
    pub fn export_selected(
        &mut self,
        ids: &[String],
        expected_generation: u64,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<HistoryExport> {
        if ids.is_empty() || ids.len() > 100 {
            return Err(HistoryError::InvalidInput);
        }
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        if unique.len() != ids.len() {
            return Err(HistoryError::InvalidInput);
        }
        self.ready(Some(expected_generation), clock)?;
        let records = ids
            .iter()
            .map(|id| record_by_id(&self.conn, id))
            .collect::<HistoryResult<Vec<_>>>()?;
        let exported_at_ms = read_meta(&self.conn)?.effective;
        Ok(HistoryExport {
            schema_version: 1,
            exported_at_ms,
            records,
        })
    }
    /// Data-only handoff; caller must start a NEW review session with fresh authority.
    pub fn restore_to_review(
        &mut self,
        id: &str,
        expected_generation: u64,
        clock: &dyn HistoryClock,
    ) -> HistoryResult<RestoredHistoryDraft> {
        let record = self.read(id, expected_generation, clock)?;
        Ok(RestoredHistoryDraft {
            text: record.text,
            history_id: record.summary.id,
            source_revision: record.summary.identity,
            source_kind: record.summary.revision_kind,
        })
    }
}
#[cfg(test)]
mod tests;
