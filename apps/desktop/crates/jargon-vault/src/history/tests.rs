use super::*;
use crate::{Vault, VaultKey, VaultResult};
use std::{cell::Cell, fs, path::PathBuf};
use tempfile::TempDir;
struct Keys(VaultKey);
impl KeyStore for Keys {
    fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
        Ok(Some(self.0.clone()))
    }
    fn insert(&self, _: &str, _: &VaultKey) -> VaultResult<()> {
        panic!("history must never create or replace the profile key")
    }
}
struct Clock {
    wall: Cell<u64>,
    mono: Cell<u64>,
}
impl Clock {
    fn new() -> Self {
        Self {
            wall: Cell::new(100 * DAY_MS),
            mono: Cell::new(0),
        }
    }
    fn advance(&self, ms: u64) {
        self.wall.set(self.wall.get() + ms);
        self.mono.set(self.mono.get() + ms);
    }
}
impl HistoryClock for Clock {
    fn sample(&self) -> HistoryResult<HistoryClockSample> {
        Ok(HistoryClockSample {
            wall_ms: self.wall.get(),
            monotonic_ms: self.mono.get(),
        })
    }
}
fn policy() -> HistoryPolicy {
    HistoryPolicy {
        enabled: true,
        ..Default::default()
    }
}
struct Fixture {
    dir: TempDir,
    path: PathBuf,
    profile: String,
    keys: Keys,
    clock: Clock,
}
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlcipher");
        Self {
            dir,
            path,
            profile: Uuid::new_v4().to_string(),
            keys: Keys(VaultKey::random().unwrap()),
            clock: Clock::new(),
        }
    }
    fn open(&self, p: HistoryPolicy) -> HistoryStore {
        HistoryStore::open(&self.path, &self.profile, &self.keys, p, &self.clock)
            .unwrap()
            .unwrap()
    }
    fn revision(&self) -> CompletedHistoryRevision {
        CompletedHistoryRevision {
            identity: HistoryRevisionIdentity {
                session_id: Uuid::new_v4().to_string(),
                generation: 1,
                revision_id: 1,
            },
            source: HistorySource::CapturedSpeech,
            revision_kind: HistoryRevisionKind::Original,
            source_revision: None,
            restored_from_history_id: None,
            completed_at_ms: self.clock.wall.get(),
            screenshot: false,
            text: "synthetic-private-history-marker-582024".into(),
        }
    }
}
fn generation(store: &mut HistoryStore, clock: &Clock) -> u64 {
    store.list(0, 100, clock).unwrap().status.generation
}
fn save(
    store: &mut HistoryStore,
    revision: &CompletedHistoryRevision,
    clock: &Clock,
) -> HistoryRecord {
    let gen = generation(store, clock);
    store.save_completed(revision, gen, clock, || true).unwrap()
}
fn error<T>(value: HistoryResult<T>) -> HistoryError {
    match value {
        Err(e) => e,
        Ok(_) => panic!("expected failure"),
    }
}
fn assert_no_plaintext(dir: &Path, marker: &str) {
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        if item.file_type().unwrap().is_file() {
            let bytes = fs::read(item.path()).unwrap();
            assert!(!bytes
                .windows(marker.len())
                .any(|part| part == marker.as_bytes()));
        }
    }
}
#[test]
fn off_by_default_creates_nothing_and_never_requests_key() {
    struct NoKeys;
    impl KeyStore for NoKeys {
        fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
            panic!("off must not request key")
        }
        fn insert(&self, _: &str, _: &VaultKey) -> VaultResult<()> {
            panic!()
        }
    }
    let f = Fixture::new();
    assert!(!HistoryPolicy::default().enabled);
    assert_eq!(
        HistoryPolicy::default().retention,
        HistoryRetention::SevenDays
    );
    assert!(HistoryStore::open(
        &f.path,
        &f.profile,
        &NoKeys,
        HistoryPolicy::default(),
        &f.clock
    )
    .unwrap()
    .is_none());
    assert_eq!(fs::read_dir(f.dir.path()).unwrap().count(), 0);
}
#[test]
fn real_encrypted_store_reopens_provenance_and_leaves_main_vault_untouched() {
    let f = Fixture::new();
    let main_path = f.dir.path().join("main.sqlcipher");
    let mut main = Vault::create_new(&main_path, &f.profile, &f.keys).unwrap();
    let mut preferences = main.preferences().unwrap();
    preferences.context_share_route = Some("synthetic-model".into());
    main.save_preferences(&preferences).unwrap();
    drop(main);
    let before = fs::read(&main_path).unwrap();
    let mut store = f.open(policy());
    let revision = f.revision();
    let record = save(&mut store, &revision, &f.clock);
    drop(store);
    assert_eq!(fs::read(&main_path).unwrap(), before);
    assert_no_plaintext(f.dir.path(), &revision.text);
    let plain = Connection::open(&f.path).unwrap();
    assert!(plain
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row
            .get::<_, i64>(0))
        .is_err());
    drop(plain);
    let mut store = f.open(policy());
    let gen = generation(&mut store, &f.clock);
    let reopened = store.read(&record.summary.id, gen, &f.clock).unwrap();
    assert_eq!(reopened.text, revision.text);
    assert_eq!(reopened.summary.identity, revision.identity);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&f.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
#[test]
fn one_seven_thirty_day_boundaries_expire_before_read_and_reopen() {
    for retention in [
        HistoryRetention::OneDay,
        HistoryRetention::SevenDays,
        HistoryRetention::ThirtyDays,
    ] {
        let f = Fixture::new();
        let p = HistoryPolicy {
            retention,
            ..policy()
        };
        let mut store = f.open(p);
        let record = save(&mut store, &f.revision(), &f.clock);
        f.clock.advance(u64::from(retention.days()) * DAY_MS - 1);
        assert_eq!(store.list(0, 10, &f.clock).unwrap().entries.len(), 1);
        f.clock.advance(1);
        drop(store);
        let mut store = f.open(p);
        assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());
        let gen = generation(&mut store, &f.clock);
        assert_eq!(
            error(store.read(&record.summary.id, gen, &f.clock)),
            HistoryError::NotFound
        );
    }
}
#[test]
fn reduction_and_stricter_policy_purge_without_extending_or_reviving() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let revision = f.revision();
    let record = save(&mut store, &revision, &f.clock);
    let long = HistoryPolicy {
        retention: HistoryRetention::ThirtyDays,
        ..policy()
    };
    store.maintain(long, &f.clock).unwrap();
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        store
            .read(&record.summary.id, gen, &f.clock)
            .unwrap()
            .summary
            .expires_at_ms,
        revision.completed_at_ms + 7 * DAY_MS
    );
    f.clock.advance(2 * DAY_MS);
    let short = HistoryPolicy {
        organization_max_age_ms: Some(DAY_MS),
        ..policy()
    };
    assert_eq!(store.maintain(short, &f.clock).unwrap().count, 0);
    store.maintain(long, &f.clock).unwrap();
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::AlreadyDeleted
    );
}
#[test]
fn delete_tombstone_and_delete_all_cutoff_reject_late_recompletion_after_restart() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let one = f.revision();
    let saved = save(&mut store, &one, &f.clock);
    let gen = generation(&mut store, &f.clock);
    store.delete(&saved.summary.id, gen, &f.clock).unwrap();
    drop(store);
    let mut store = f.open(policy());
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&one, gen, &f.clock, || true)),
        HistoryError::AlreadyDeleted
    );
    f.clock.advance(1);
    let two = f.revision();
    save(&mut store, &two, &f.clock);
    let gen = generation(&mut store, &f.clock);
    store.delete_all(gen, &f.clock).unwrap();
    drop(store);
    let mut store = f.open(policy());
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&two, gen, &f.clock, || true)),
        HistoryError::AlreadyDeleted
    );
    assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());
    f.clock.advance(1);
    save(&mut store, &f.revision(), &f.clock);
}
#[test]
fn disable_purges_on_startup_and_reenable_never_recovers_old_rows() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let revision = f.revision();
    save(&mut store, &revision, &f.clock);
    drop(store);
    let mut store = f.open(HistoryPolicy::default());
    let page = store.list(0, 10, &f.clock).unwrap();
    assert!(!page.status.enabled);
    assert!(page.entries.is_empty());
    store.maintain(policy(), &f.clock).unwrap();
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::AlreadyDeleted
    );
}
#[test]
fn rollback_purges_and_blocks_until_wall_clock_recovers() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    save(&mut store, &f.revision(), &f.clock);
    f.clock.wall.set(f.clock.wall.get() - 1000);
    f.clock.mono.set(10);
    let page = store.list(0, 10, &f.clock).unwrap();
    assert!(page.status.clock_rollback);
    assert!(page.entries.is_empty());
    let gen = page.status.generation;
    assert_eq!(
        error(store.save_completed(&f.revision(), gen, &f.clock, || true)),
        HistoryError::ClockRollback
    );
    drop(store);
    let mut store = f.open(policy());
    assert!(store.list(0, 10, &f.clock).unwrap().status.clock_rollback);
    f.clock.advance(2000);
    assert!(!store.list(0, 10, &f.clock).unwrap().status.clock_rollback);
    save(&mut store, &f.revision(), &f.clock);
}
#[test]
fn monotonic_elapsed_prevents_frozen_wall_clock_extending_retention() {
    let f = Fixture::new();
    let mut store = f.open(HistoryPolicy {
        retention: HistoryRetention::OneDay,
        ..policy()
    });
    save(&mut store, &f.revision(), &f.clock);
    f.clock.mono.set(DAY_MS);
    assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());
}
#[test]
fn exact_source_identity_is_idempotent_and_changed_payload_refused() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let mut revision = f.revision();
    let first = save(&mut store, &revision, &f.clock);
    assert_eq!(
        save(&mut store, &revision, &f.clock).summary.id,
        first.summary.id
    );
    revision.text = "different synthetic revision with reused identity".into();
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::SourceConflict
    );
}
#[test]
fn selected_export_is_exact_and_stale_view_or_restore_is_rejected() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let one = save(&mut store, &f.revision(), &f.clock);
    let two = save(&mut store, &f.revision(), &f.clock);
    let gen = generation(&mut store, &f.clock);
    let export = store
        .export_selected(std::slice::from_ref(&one.summary.id), gen, &f.clock)
        .unwrap();
    assert_eq!(export.records.len(), 1);
    assert_eq!(export.records[0].summary.id, one.summary.id);
    let restored = store
        .restore_to_review(&two.summary.id, gen, &f.clock)
        .unwrap();
    assert_eq!(restored.source_revision, two.summary.identity);
    assert_eq!(restored.history_id, two.summary.id);
    store.delete(&two.summary.id, gen, &f.clock).unwrap();
    assert_eq!(
        error(store.restore_to_review(&two.summary.id, gen, &f.clock)),
        HistoryError::StaleGeneration
    );
    assert_eq!(
        error(store.export_selected(&[one.summary.id, two.summary.id], gen, &f.clock)),
        HistoryError::StaleGeneration
    );
}
#[test]
fn immutable_kind_and_parent_provenance_support_review_without_execution() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let original = f.revision();
    let saved = save(&mut store, &original, &f.clock);
    for kind in [
        HistoryRevisionKind::Mapped,
        HistoryRevisionKind::Proposed,
        HistoryRevisionKind::UserEdit,
    ] {
        let mut next = f.revision();
        next.revision_kind = kind;
        next.source_revision = Some(original.identity.clone());
        let record = save(&mut store, &next, &f.clock);
        assert_eq!(record.summary.revision_kind, kind);
    }
    let mut restored = f.revision();
    restored.source = HistorySource::RestoredHistory;
    restored.revision_kind = HistoryRevisionKind::Restored;
    restored.source_revision = Some(original.identity);
    restored.restored_from_history_id = Some(saved.summary.id);
    save(&mut store, &restored, &f.clock);
}
#[test]
fn eligibility_and_bounds_refuse_malformed_and_future_inputs() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let mut revision = f.revision();
    revision.revision_kind = HistoryRevisionKind::Mapped;
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::InvalidInput
    );
    revision = f.revision();
    revision.completed_at_ms += 1;
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::InvalidInput
    );
    revision = f.revision();
    revision.text = "x".repeat(MAX_TEXT + 1);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::InvalidInput
    );
    assert_eq!(
        error(store.export_selected(&[], gen, &f.clock)),
        HistoryError::InvalidInput
    );
    assert_eq!(
        error(store.list(0, 101, &f.clock)),
        HistoryError::InvalidInput
    );
    revision = f.revision();
    revision.text = "\u{1}".repeat(MAX_TEXT);
    let saved = save(&mut store, &revision, &f.clock);
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        store
            .read(&saved.summary.id, gen, &f.clock)
            .unwrap()
            .text
            .len(),
        MAX_TEXT
    );
}
#[test]
fn actual_sqlite_disk_full_keeps_committed_history_and_reports_failure() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let first = save(&mut store, &f.revision(), &f.clock);
    let pages: u32 = store
        .conn
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    store
        .conn
        .pragma_update(None, "max_page_count", pages)
        .unwrap();
    let mut revision = f.revision();
    revision.text = "synthetic-large-row-".repeat(3000);
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::Vault(VaultError::DiskFull)
    );
    drop(store);
    let mut store = f.open(policy());
    let page = store.list(0, 10, &f.clock).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].summary.id, first.summary.id);
}
#[test]
fn history_schema_migration_is_transactional_and_enforces_current_retention() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    save(&mut store, &f.revision(), &f.clock);
    store
        .conn
        .execute_batch("DROP TABLE history_tombstones; PRAGMA user_version=1;")
        .unwrap();
    drop(store);
    f.clock.advance(2 * DAY_MS);
    let mut store = f.open(HistoryPolicy {
        retention: HistoryRetention::OneDay,
        ..policy()
    });
    assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());
    assert_eq!(
        store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap(),
        SCHEMA
    );
    assert!(!fs::read_dir(f.dir.path()).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("backup")));
}
#[test]
fn failed_migration_future_schema_and_wrong_database_preserve_source() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    save(&mut store, &f.revision(), &f.clock);
    store.conn.pragma_update(None, "user_version", 1).unwrap();
    drop(store);
    assert_eq!(
        error(HistoryStore::open(
            &f.path,
            &f.profile,
            &f.keys,
            policy(),
            &f.clock
        )),
        HistoryError::Vault(VaultError::MigrationFailed)
    );
    let conn = connect(&f.path, &f.keys.0).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM history_entries", [], |row| row
            .get::<_, u32>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap(),
        1
    );
    conn.pragma_update(None, "user_version", SCHEMA + 1)
        .unwrap();
    drop(conn);
    assert_eq!(
        error(HistoryStore::open(
            &f.path,
            &f.profile,
            &f.keys,
            policy(),
            &f.clock
        )),
        HistoryError::Vault(VaultError::FutureSchema(SCHEMA + 1))
    );
    let main = f.dir.path().join("main.sqlcipher");
    drop(Vault::create_new(&main, &f.profile, &f.keys).unwrap());
    assert_eq!(
        error(HistoryStore::open(
            &main,
            &f.profile,
            &f.keys,
            policy(),
            &f.clock
        )),
        HistoryError::Vault(VaultError::InvalidInput)
    );
}
#[test]
fn missing_denied_wrong_keys_never_replace_history() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    save(&mut store, &f.revision(), &f.clock);
    drop(store);
    let before = fs::read(&f.path).unwrap();
    struct Missing;
    impl KeyStore for Missing {
        fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
            Ok(None)
        }
        fn insert(&self, _: &str, _: &VaultKey) -> VaultResult<()> {
            panic!()
        }
    }
    struct Denied;
    impl KeyStore for Denied {
        fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
            Err(VaultError::KeychainLockedOrDenied)
        }
        fn insert(&self, _: &str, _: &VaultKey) -> VaultResult<()> {
            panic!()
        }
    }
    assert_eq!(
        error(HistoryStore::open(
            &f.path,
            &f.profile,
            &Missing,
            policy(),
            &f.clock
        )),
        HistoryError::Vault(VaultError::MissingKey)
    );
    assert_eq!(
        error(HistoryStore::open(
            &f.path,
            &f.profile,
            &Denied,
            policy(),
            &f.clock
        )),
        HistoryError::Vault(VaultError::KeychainLockedOrDenied)
    );
    assert_eq!(
        error(HistoryStore::open(
            &f.path,
            &f.profile,
            &Keys(VaultKey::random().unwrap()),
            policy(),
            &f.clock
        )),
        HistoryError::Vault(VaultError::CorruptOrWrongKey)
    );
    assert_eq!(fs::read(&f.path).unwrap(), before);
}
#[test]
fn crash_before_delete_commit_recovers_old_state_then_disable_purges_before_exposure() {
    const CHILD: &str = "JARGON_HISTORY_CRASH_FIXTURE";
    if let Ok(path) = std::env::var(CHILD) {
        let key = VaultKey(zeroize::Zeroizing::new([73; 32]));
        let mut conn = connect(Path::new(&path), &key).unwrap();
        conn.execute_batch("PRAGMA cache_size=1;").unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        tx.execute("DELETE FROM history_entries", []).unwrap();
        tx.execute("UPDATE history_meta SET generation=999", [])
            .unwrap();
        std::process::exit(86); // No Rust/SQLite destructors: real process exit before COMMIT.
    }
    let mut f = Fixture::new();
    f.keys = Keys(VaultKey(zeroize::Zeroizing::new([73; 32])));
    let mut store = f.open(policy());
    save(&mut store, &f.revision(), &f.clock);
    drop(store);
    let status=std::process::Command::new(std::env::current_exe().unwrap()).arg("history::tests::crash_before_delete_commit_recovers_old_state_then_disable_purges_before_exposure").arg("--exact").env(CHILD,&f.path).status().unwrap();
    assert_eq!(status.code(), Some(86));
    let mut store = f.open(policy());
    assert_eq!(store.list(0, 10, &f.clock).unwrap().entries.len(), 1);
    drop(store);
    let mut store = f.open(HistoryPolicy::default());
    assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());
    assert_no_plaintext(f.dir.path(), "synthetic-private-history-marker-582024");
}

#[test]
fn privacy_transition_invalidates_view_export_and_restore_without_deleting_opted_rows() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let record = save(&mut store, &f.revision(), &f.clock);
    let gen = generation(&mut store, &f.clock);
    let status = store.invalidate_views(&f.clock).unwrap();
    assert_eq!(status.count, 1);
    assert!(status.generation > gen);
    assert_eq!(
        error(store.read(&record.summary.id, gen, &f.clock)),
        HistoryError::StaleGeneration
    );
    assert_eq!(
        error(store.export_selected(std::slice::from_ref(&record.summary.id), gen, &f.clock)),
        HistoryError::StaleGeneration
    );
    assert_eq!(
        error(store.restore_to_review(&record.summary.id, gen, &f.clock)),
        HistoryError::StaleGeneration
    );
}

#[test]
fn stale_host_authority_rejects_durable_save_and_callback_is_once() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let revision = f.revision();
    let gen = generation(&mut store, &f.clock);
    let calls = Cell::new(0);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || {
            calls.set(calls.get() + 1);
            false
        })),
        HistoryError::AuthorizationRejected
    );
    assert_eq!(calls.get(), 1);
    assert_eq!(store.list(0, 10, &f.clock).unwrap().status.count, 0);
    drop(store);
    let mut store = f.open(policy());
    assert_eq!(store.list(0, 10, &f.clock).unwrap().status.count, 0);
    let gen = generation(&mut store, &f.clock);
    store
        .save_completed(&revision, gen, &f.clock, || {
            calls.set(calls.get() + 1);
            true
        })
        .unwrap();
    assert_eq!(calls.get(), 2);
}

#[test]
fn wire_numbers_are_exact_js_numbers_and_unsafe_clocks_are_refused() {
    for declaration in [
        HistorySummary::decl(),
        HistoryStatus::decl(),
        HistoryExport::decl(),
    ] {
        assert!(!declaration.contains("bigint"));
        assert!(declaration.contains("number"));
    }
    let f = Fixture::new();
    let mut store = f.open(policy());
    let mut revision = f.revision();
    revision.completed_at_ms = MAX_CLOCK + 1;
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&revision, gen, &f.clock, || true)),
        HistoryError::InvalidInput
    );
    f.clock.wall.set(MAX_CLOCK + 1);
    assert_eq!(
        error(store.list(0, 10, &f.clock)),
        HistoryError::ClockUnavailable
    );
    assert_eq!(advance(MAX_WIRE).unwrap_err(), HistoryError::TooLarge);
}
#[test]
fn saves_reserve_tombstone_capacity_so_later_deletion_remains_available() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    // Populate actual tombstone rows near the admission ceiling without thousands of key operations.
    store.conn.execute("WITH RECURSIVE ids(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM ids WHERE x<9999) INSERT INTO history_tombstones SELECT printf('synthetic-%d',x),1,1,?1 FROM ids",[sql(f.clock.wall.get()).unwrap()]).unwrap();
    let record = save(&mut store, &f.revision(), &f.clock);
    let gen = generation(&mut store, &f.clock);
    assert_eq!(
        error(store.save_completed(&f.revision(), gen, &f.clock, || true)),
        HistoryError::TooLarge
    );
    store.delete(&record.summary.id, gen, &f.clock).unwrap();
    let count: u32 = store
        .conn
        .query_row("SELECT count(*) FROM history_tombstones", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(count, MAX_TOMBSTONES);
    assert_eq!(store.list(0, 10, &f.clock).unwrap().status.count, 0);
}

#[test]
fn exact_spoken_expansion_preserves_captured_speech_and_original_parent() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let original = f.revision();
    let mut expansion = f.revision();
    expansion.revision_kind = HistoryRevisionKind::ExactExpansion;
    expansion.source_revision = Some(original.identity.clone());
    let record = save(&mut store, &expansion, &f.clock);
    assert_eq!(record.summary.source, HistorySource::CapturedSpeech);
    assert_eq!(
        record.summary.revision_kind,
        HistoryRevisionKind::ExactExpansion
    );
    assert_eq!(record.summary.source_revision, Some(original.identity));
    let mut selected = f.revision();
    selected.source = HistorySource::SelectedCodePhrase;
    selected.revision_kind = HistoryRevisionKind::ExactExpansion;
    save(&mut store, &selected, &f.clock);
}
#[test]
fn explicit_updater_backup_is_encrypted_consistent_and_no_overwrite() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let revision = f.revision();
    save(&mut store, &revision, &f.clock);
    let checkpoint = f.dir.path().join("updater-checkpoint.sqlcipher");
    store.backup(&checkpoint).unwrap();
    assert_eq!(store.schema_version().unwrap(), HISTORY_SCHEMA_VERSION);
    assert!(store.backup(&checkpoint).is_err());
    drop(store);
    let mut snapshot = HistoryStore::open(&checkpoint, &f.profile, &f.keys, policy(), &f.clock)
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.list(0, 100, &f.clock).unwrap().entries.len(), 1);
    drop(snapshot);
    assert_no_plaintext(f.dir.path(), &revision.text);
    // Personal and history schemas are intentionally distinct.
    assert!(Vault::open(&checkpoint, &f.profile, &f.keys).is_err());
}
#[test]
fn list_snippet_is_first_line_truncated_and_disappears_with_the_record() {
    // Snippets let the user recognise their own saved text in the list. They
    // are derived at list time only: deleting the record, or turning history
    // off, must leave no snippet behind.
    let f = Fixture::new();
    let mut store = f.open(policy());
    let mut revision = f.revision();
    let long = "word ".repeat(40);
    revision.text = format!("\n\n   {}  \nsecond line never shown", long);
    let saved = save(&mut store, &revision, &f.clock);
    let page = store.list(0, 10, &f.clock).unwrap();
    assert_eq!(page.entries.len(), 1);
    let entry = &page.entries[0];
    assert_eq!(entry.summary, saved.summary);
    assert!(entry.snippet.starts_with("word word"));
    assert!(entry.snippet.ends_with('…'));
    assert_eq!(entry.snippet.chars().count(), SNIPPET_CHARS);
    assert!(!entry.snippet.contains("second line"));

    let gen = generation(&mut store, &f.clock);
    store.delete(&saved.summary.id, gen, &f.clock).unwrap();
    assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());

    f.clock.advance(1);
    save(&mut store, &f.revision(), &f.clock);
    drop(store);
    let mut store = f.open(HistoryPolicy::default());
    assert!(store.list(0, 10, &f.clock).unwrap().entries.is_empty());
}
#[test]
fn snippet_keeps_short_text_and_respects_char_boundaries() {
    assert_eq!(snippet("  Hello   world  "), "Hello world");
    assert_eq!(snippet(""), "");
    let accented = "é".repeat(100);
    let cut = snippet(&accented);
    assert_eq!(cut.chars().count(), SNIPPET_CHARS + 1);
    assert!(cut.ends_with('…'));
}
#[test]
fn a_screenshot_flag_is_kept_listed_and_reopened() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let mut revision = f.revision();
    revision.screenshot = true;
    let record = save(&mut store, &revision, &f.clock);
    assert!(record.summary.screenshot);
    let plain = save(&mut store, &f.revision(), &f.clock);
    assert!(!plain.summary.screenshot);
    drop(store);
    let mut store = f.open(policy());
    let gen = generation(&mut store, &f.clock);
    assert!(
        store
            .read(&record.summary.id, gen, &f.clock)
            .unwrap()
            .summary
            .screenshot
    );
    let listed = store.list(0, 100, &f.clock).unwrap();
    let flag = |id: &str| {
        listed
            .entries
            .iter()
            .find(|e| e.summary.id == id)
            .map(|e| e.summary.screenshot)
    };
    assert_eq!(flag(&record.summary.id), Some(true));
    assert_eq!(flag(&plain.summary.id), Some(false));
}
#[test]
fn a_record_saved_before_screenshots_were_recorded_reads_as_without_one() {
    let f = Fixture::new();
    let mut store = f.open(policy());
    let mut revision = f.revision();
    revision.screenshot = true;
    let record = save(&mut store, &revision, &f.clock);
    let mut old = serde_json::to_value(&record).unwrap();
    old["summary"].as_object_mut().unwrap().remove("screenshot");
    let decoded = decode(old.to_string(), record.summary.expires_at_ms).unwrap();
    assert!(!decoded.summary.screenshot);
    assert_eq!(decoded.text, record.text);
}
