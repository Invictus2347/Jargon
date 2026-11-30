//! Native history controller. Root supplies runtime reservation/selection/review
//! authority and the native export picker; this module never accepts renderer text.
pub use jargon_domain::history_contract::{
    HistoryCommand, HistoryEffect, HistoryReply, HistorySelection,
};
use jargon_vault::{
    history::{
        CompletedHistoryRevision, HistoryPage, HistoryPolicy, HistoryRevisionIdentity,
        HistoryStatus, HistoryStore, RestoredHistoryDraft, SystemHistoryClock,
    },
    KeychainStore,
};
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
};

const MAX_REQUEST_BYTES: usize = 16 * 1024;
/// Root adapter holds a RuntimeReservation and uses authority -> settings read ->
/// history/store ordering. No implementation may reenter runtime from store callbacks.
pub trait HistoryHost {
    /// Read actual persisted preferences/current work cap; fail on unavailable settings.
    fn policy(&self) -> Result<HistoryPolicy, String>;
    fn commit<T>(&self, operation: impl FnOnce() -> Result<T, String>) -> Result<T, String>;
    /// Construct exact eligible native completed text/provenance under runtime authority.
    fn commit_selected<T>(
        &self,
        session: HistoryRevisionIdentity,
        selection: HistorySelection,
        operation: impl FnOnce(CompletedHistoryRevision) -> Result<T, String>,
    ) -> Result<T, String>;
    /// Hold runtime authority, prepare history text, create NEW review, then publish after unlock.
    fn commit_restore(
        &self,
        prepare: impl FnOnce() -> Result<RestoredHistoryDraft, String>,
    ) -> Result<(), String>;
    /// Native save dialog before authority/store locks. Renderer paths are never accepted.
    fn choose_export_destination(&self) -> Result<Option<PathBuf>, String>;
}
/// Root manages one controller. The private path/profile/service are native app configuration.
pub struct HistoryState {
    path: PathBuf,
    profile_id: String,
    keychain_service: String,
    store: Mutex<Option<HistoryStore>>,
    clock: SystemHistoryClock,
    epoch: AtomicU64,
    suspended: AtomicBool,
    update_maintenance: AtomicBool,
    privacy_gate: Mutex<()>,
}
pub(crate) struct HistoryUpdateGuard<'a> {
    state: &'a HistoryState,
    slot: std::sync::MutexGuard<'a, Option<HistoryStore>>,
    _privacy: std::sync::MutexGuard<'a, ()>,
}
impl HistoryState {
    pub(crate) fn schema_for_update_health(
        &self,
        policy: HistoryPolicy,
    ) -> Result<Option<u32>, String> {
        let epoch = self.epoch.load(Ordering::Acquire);
        self.with_store(policy, epoch, |store| {
            store
                .map(|store| store.schema_version().map_err(|e| e.to_string()))
                .transpose()
        })
    }
    pub(crate) fn begin_update_maintenance(&self) -> Result<HistoryUpdateGuard<'_>, String> {
        let privacy = self
            .privacy_gate
            .lock()
            .map_err(|_| "History is unavailable.")?;
        self.update_maintenance.store(true, Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let slot = self.store.lock().map_err(|_| "History is unavailable.")?;
        Ok(HistoryUpdateGuard {
            state: self,
            slot,
            _privacy: privacy,
        })
    }
    pub(crate) fn end_update_maintenance(&self) -> Result<(), String> {
        let _privacy = self
            .privacy_gate
            .lock()
            .map_err(|_| "History is unavailable.")?;
        self.update_maintenance.store(false, Ordering::Release);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }
}
impl HistoryUpdateGuard<'_> {
    pub(crate) fn close(&mut self) {
        self.slot.take();
    }
    pub(crate) fn checkpoint(
        &mut self,
        destination: &Path,
        policy: HistoryPolicy,
        cancel: &AtomicBool,
    ) -> Result<Option<jargon_domain::update_recovery::VaultCheckpoint>, String> {
        if self.slot.is_none() {
            if !self
                .state
                .path
                .try_exists()
                .map_err(|_| "History is unavailable.")?
            {
                return Ok(None);
            }
            let keys = KeychainStore::new(self.state.keychain_service.clone())
                .map_err(|e| e.to_string())?;
            *self.slot = HistoryStore::open(
                &self.state.path,
                &self.state.profile_id,
                &keys,
                policy,
                &self.state.clock,
            )
            .map_err(|e| e.to_string())?;
        }
        let store = self.slot.as_ref().ok_or("History is unavailable.")?;
        store.backup(destination).map_err(|e| e.to_string())?;
        let schema = store.schema_version().map_err(|e| e.to_string())?;
        self.close();
        Ok(Some(jargon_domain::update_recovery::VaultCheckpoint {
            source_digest: jargon_domain::update_recovery::hash_file(
                &self.state.path,
                jargon_domain::update_recovery::MAX_VAULT_BYTES,
                cancel,
            )
            .map_err(|e| e.to_string())?,
            schema,
        }))
    }
}
impl HistoryState {
    pub fn new(path: PathBuf, profile_id: String, keychain_service: String) -> Self {
        Self {
            path,
            profile_id,
            keychain_service,
            store: Mutex::new(None),
            clock: SystemHistoryClock::default(),
            epoch: AtomicU64::new(1),
            suspended: AtomicBool::new(false),
            update_maintenance: AtomicBool::new(false),
            privacy_gate: Mutex::new(()),
        }
    }
    fn check_epoch(&self, epoch: u64) -> Result<(), String> {
        if self.update_maintenance.load(Ordering::Acquire) {
            return Err("Encrypted history is paused for update recovery.".into());
        }
        if self.epoch.load(Ordering::Acquire) == epoch {
            Ok(())
        } else {
            Err("History review changed or was cleared. Refresh before continuing.".into())
        }
    }
    fn with_store<T>(
        &self,
        policy: HistoryPolicy,
        epoch: u64,
        operation: impl FnOnce(Option<&mut HistoryStore>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.check_epoch(epoch)?;
        let mut slot = self.store.lock().map_err(|_| "History is unavailable.")?;
        self.check_epoch(epoch)?;
        if slot.is_none() {
            // Disabled+absent does not create the directory or access Keychain.
            if policy.enabled
                || self
                    .path
                    .try_exists()
                    .map_err(|_| "Could not inspect encrypted history.")?
            {
                let keys =
                    KeychainStore::new(self.keychain_service.clone()).map_err(|e| e.to_string())?;
                *slot =
                    HistoryStore::open(&self.path, &self.profile_id, &keys, policy, &self.clock)
                        .map_err(|e| e.to_string())?;
            }
        }
        self.check_epoch(epoch)?;
        if let Some(store) = slot.as_mut() {
            store
                .maintain(policy, &self.clock)
                .map_err(|e| e.to_string())?;
        }
        operation(slot.as_mut())
    }
    /// Root startup/timer/current-policy hook, on a blocking worker. No runtime reentry.
    pub fn maintain(&self, policy: HistoryPolicy) -> Result<HistoryStatus, String> {
        let epoch = self.epoch.load(Ordering::Acquire);
        let status = self.with_store(policy, epoch, |store| match store {
            Some(store) => store
                .maintain(policy, &self.clock)
                .map_err(|e| e.to_string()),
            None => empty_status(policy),
        })?;
        self.check_epoch(epoch)?;
        Ok(status)
    }
    /// Immediate in-memory invalidation, then storage generation barrier. Never opens Keychain.
    pub fn invalidate_views(&self) -> Result<(), String> {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        if let Some(store) = self
            .store
            .lock()
            .map_err(|_| "History is unavailable.")?
            .as_mut()
        {
            store
                .invalidate_views(&self.clock)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    /// Quit/profile transition drops the connection after invalidating pending view responses.
    pub fn suspend(&self) -> Result<(), String> {
        let _privacy = self
            .privacy_gate
            .lock()
            .map_err(|_| "History privacy state is unavailable.")?;
        self.suspended.store(true, Ordering::Release);
        self.close()
    }
    fn reopen_at(&self, epoch: u64) -> Result<(), String> {
        let _privacy = self
            .privacy_gate
            .lock()
            .map_err(|_| "History privacy state is unavailable.")?;
        self.check_epoch(epoch)?;
        self.suspended.store(false, Ordering::Release);
        Ok(())
    }
    pub fn close(&self) -> Result<(), String> {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.store
            .lock()
            .map_err(|_| "History is unavailable.")?
            .take();
        Ok(())
    }
    fn validate_export_destination(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("The export location is unavailable.")?;
        let destination =
            std::fs::canonicalize(parent).map_err(|_| "The export directory is unavailable.")?;
        if self
            .path
            .parent()
            .and_then(|folder| std::fs::canonicalize(folder).ok())
            .as_ref()
            .is_some_and(|private| destination.starts_with(private))
        {
            return Err(
                "Choose an export location outside Jargon's private data directory.".into(),
            );
        }
        Ok(())
    }
    /// Run on a blocking worker inside root's registered `history_ipc` wrapper.
    pub fn handle(&self, host: &impl HistoryHost, payload: &str) -> Result<HistoryReply, String> {
        let command: HistoryCommand = jargon_domain::json_payload::decode_bounded(
            payload,
            MAX_REQUEST_BYTES,
            "History request exceeds the limit.",
            "Unsupported history request.",
        )?;
        match command {
            HistoryCommand::Dismiss {} => {
                self.invalidate_views()?;
                Ok(HistoryReply::Dismissed {})
            }
            HistoryCommand::Reopen {} => {
                let epoch = self.epoch.load(Ordering::Acquire);
                host.commit(|| {
                    self.reopen_at(epoch)?;
                    Ok(HistoryReply::Dismissed {})
                })
            }
            HistoryCommand::List { offset, limit } => {
                let epoch = self.open_epoch()?;
                let reply = self.in_store(host, epoch, |store, policy| {
                    let page = match store {
                        Some(store) => store
                            .list(offset, limit, &self.clock)
                            .map_err(|e| e.to_string())?,
                        None => {
                            if limit == 0 || limit > 100 || offset > 1000 {
                                return Err("Unsupported history page.".into());
                            }
                            HistoryPage {
                                status: empty_status(policy)?,
                                entries: vec![],
                                next_offset: None,
                            }
                        }
                    };
                    Ok(HistoryReply::Page { page })
                })?;
                self.settle(epoch, reply)
            }
            HistoryCommand::Read {
                id,
                expected_generation,
            } => {
                let epoch = self.open_epoch()?;
                let reply = self.in_store(host, epoch, |store, _| {
                    let record = required(store)?
                        .read(&id, expected_generation, &self.clock)
                        .map_err(|e| e.to_string())?;
                    Ok(HistoryReply::Record {
                        record,
                        generation: expected_generation,
                    })
                })?;
                self.settle(epoch, reply)
            }
            HistoryCommand::SaveSelected {
                session,
                selection,
                expected_generation,
            } => {
                let epoch = self.open_epoch()?;
                let reply =
                    self.save_selected(host, epoch, session, selection, expected_generation)?;
                self.settle(epoch, reply)
            }
            HistoryCommand::Delete {
                id,
                expected_generation,
            } => {
                let epoch = self.open_epoch()?;
                let reply = self.in_store(host, epoch, |store, _| {
                    let status = required(store)?
                        .delete(&id, expected_generation, &self.clock)
                        .map_err(|e| e.to_string())?;
                    Ok(HistoryReply::Changed { status })
                })?;
                self.settle(epoch, reply)
            }
            HistoryCommand::DeleteAll {
                expected_generation,
            } => {
                let epoch = self.open_epoch()?;
                let reply = self.in_store(host, epoch, |store, policy| {
                    let status = match store {
                        Some(store) => store
                            .delete_all(expected_generation, &self.clock)
                            .map_err(|e| e.to_string())?,
                        None => {
                            if expected_generation != 0 {
                                return Err("History changed. Refresh before deleting.".into());
                            }
                            empty_status(policy)?
                        }
                    };
                    Ok(HistoryReply::Changed { status })
                })?;
                self.settle(epoch, reply)
            }
            HistoryCommand::ExportSelected {
                ids,
                expected_generation,
            } => {
                let epoch = self.open_epoch()?;
                self.export_selected(host, epoch, &ids, expected_generation)
            }
            HistoryCommand::RestoreToReview {
                id,
                expected_generation,
            } => {
                let epoch = self.open_epoch()?;
                host.commit_restore(|| {
                    let policy = host.policy()?;
                    self.with_store(policy, epoch, |store| {
                        required(store)?
                            .restore_to_review(&id, expected_generation, &self.clock)
                            .map_err(|e| e.to_string())
                    })
                })?;
                self.settle(epoch, HistoryReply::Restored {})
            }
        }
    }
    /// The view epoch a request works against, unless history is hidden for privacy.
    fn open_epoch(&self) -> Result<u64, String> {
        let epoch = self.epoch.load(Ordering::Acquire);
        if self.suspended.load(Ordering::Acquire) {
            return Err(
                "History was hidden for privacy. Explicitly reopen history to continue.".into(),
            );
        }
        Ok(epoch)
    }
    /// The store, under host authority and the current persisted policy.
    fn in_store<T>(
        &self,
        host: &impl HistoryHost,
        epoch: u64,
        operation: impl FnOnce(Option<&mut HistoryStore>, HistoryPolicy) -> Result<T, String>,
    ) -> Result<T, String> {
        host.commit(|| {
            let policy = host.policy()?;
            self.with_store(policy, epoch, |store| operation(store, policy))
        })
    }
    fn save_selected(
        &self,
        host: &impl HistoryHost,
        epoch: u64,
        session: HistoryRevisionIdentity,
        selection: HistorySelection,
        expected_generation: u64,
    ) -> Result<HistoryReply, String> {
        host.commit_selected(session, selection, |revision| {
            let policy = host.policy()?;
            self.with_store(policy, epoch, |store| {
                let store = required(store)?;
                let record = store
                    .save_completed(&revision, expected_generation, &self.clock, || {
                        self.epoch.load(Ordering::Acquire) == epoch
                    })
                    .map_err(|e| e.to_string())?;
                let status = store
                    .maintain(policy, &self.clock)
                    .map_err(|e| e.to_string())?;
                Ok(HistoryReply::Saved {
                    id: record.summary.id,
                    status,
                })
            })
        })
    }
    /// A refused or cancelled export answers directly; a finished one is settled like any effect.
    fn export_selected(
        &self,
        host: &impl HistoryHost,
        epoch: u64,
        ids: &[String],
        expected_generation: u64,
    ) -> Result<HistoryReply, String> {
        if ids.is_empty() || ids.len() > 100 {
            return Err("Choose between 1 and 100 saved revisions to export.".into());
        }
        let Some(path) = host.choose_export_destination()? else {
            return Ok(HistoryReply::Cancelled {});
        };
        self.validate_export_destination(&path)?;
        let reply = host.commit(|| {
            let policy = host.policy()?;
            let export = self.with_store(policy, epoch, |store| {
                required(store)?
                    .export_selected(ids, expected_generation, &self.clock)
                    .map_err(|e| e.to_string())
            })?;
            let count = export.records.len() as u32;
            let mut bytes = serde_json::to_vec_pretty(&export)
                .map_err(|_| "Could not prepare the selected history export.")?;
            let result = self
                .check_epoch(epoch)
                .and_then(|()| atomic_export(&path, &bytes));
            bytes.fill(0);
            result?;
            Ok(HistoryReply::Exported { count })
        })?;
        self.settle(epoch, reply)
    }
    /// A committed side effect cannot be undone by view invalidation. When the view changed
    /// meanwhile, report its outcome without returning content or obsolete status metadata.
    fn settle(&self, epoch: u64, reply: HistoryReply) -> Result<HistoryReply, String> {
        if self.check_epoch(epoch).is_err() {
            let effect = match reply {
                HistoryReply::Saved { .. } => HistoryEffect::Save,
                HistoryReply::Changed { .. } => HistoryEffect::Delete,
                HistoryReply::Exported { .. } => HistoryEffect::Export,
                HistoryReply::Restored {} => HistoryEffect::Restore,
                _ => {
                    return Err(
                        "History review changed or was cleared. Refresh before continuing.".into(),
                    )
                }
            };
            return Ok(HistoryReply::Committed { effect });
        }
        Ok(reply)
    }
}
fn required(store: Option<&mut HistoryStore>) -> Result<&mut HistoryStore, String> {
    store
        .ok_or_else(|| "Text history is off. Turn it on before saving a completed revision.".into())
}
fn empty_status(policy: HistoryPolicy) -> Result<HistoryStatus, String> {
    if policy.enabled {
        return Err("Encrypted history did not open.".into());
    }
    if policy.organization_max_age_ms == Some(0) {
        return Err("Unsupported history policy.".into());
    }
    Ok(HistoryStatus {
        enabled: false,
        retention: policy.retention,
        effective_max_age_ms: (u64::from(policy.retention.days()) * 86_400_000)
            .min(policy.organization_max_age_ms.unwrap_or(30 * 86_400_000)),
        generation: 0,
        count: 0,
        clock_rollback: false,
    })
}
fn atomic_export(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("The export location is unavailable.")?;
    let temporary = parent.join(format!(".jargon-history-export-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|_| "Could not create the selected history export.")?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| "Could not write the complete history export.")?;
        std::fs::rename(&temporary, path)
            .map_err(|_| "Could not publish the completed history export.")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use jargon_vault::{
        history::{HistoryClock, HistoryRevisionKind, HistorySource},
        KeyStore, Vault, VaultKey, VaultResult,
    };
    use std::cell::{Cell, RefCell};
    #[derive(Default)]
    struct Keys(Mutex<Option<VaultKey>>);
    impl KeyStore for Keys {
        fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn insert(&self, _: &str, key: &VaultKey) -> VaultResult<()> {
            *self.0.lock().unwrap() = Some(key.clone());
            Ok(())
        }
    }
    struct Host {
        policy: HistoryPolicy,
        allowed: Cell<bool>,
        revision: RefCell<Option<CompletedHistoryRevision>>,
        destination: Option<PathBuf>,
        restored: RefCell<Option<RestoredHistoryDraft>>,
        picks: Cell<usize>,
    }
    impl Host {
        fn new(policy: HistoryPolicy) -> Self {
            Self {
                policy,
                allowed: Cell::new(true),
                revision: RefCell::new(None),
                destination: None,
                restored: RefCell::new(None),
                picks: Cell::new(0),
            }
        }
    }
    impl HistoryHost for Host {
        fn policy(&self) -> Result<HistoryPolicy, String> {
            Ok(self.policy)
        }
        fn commit<T>(&self, operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
            if !self.allowed.get() {
                return Err("Synthetic stale native authority".into());
            }
            operation()
        }
        fn commit_selected<T>(
            &self,
            session: HistoryRevisionIdentity,
            _selection: HistorySelection,
            operation: impl FnOnce(CompletedHistoryRevision) -> Result<T, String>,
        ) -> Result<T, String> {
            self.commit(|| {
                let revision = self
                    .revision
                    .borrow_mut()
                    .take()
                    .ok_or("No synthetic completed revision")?;
                if revision.identity != session {
                    return Err("Synthetic stale native revision".into());
                }
                operation(revision)
            })
        }
        fn commit_restore(
            &self,
            prepare: impl FnOnce() -> Result<RestoredHistoryDraft, String>,
        ) -> Result<(), String> {
            self.commit(|| {
                *self.restored.borrow_mut() = Some(prepare()?);
                Ok(())
            })
        }
        fn choose_export_destination(&self) -> Result<Option<PathBuf>, String> {
            self.picks.set(self.picks.get() + 1);
            Ok(self.destination.clone())
        }
    }
    struct Fixture {
        dir: tempfile::TempDir,
        state: HistoryState,
        host: Host,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let private = dir.path().join("private");
            std::fs::create_dir(&private).unwrap();
            let profile = uuid::Uuid::new_v4().to_string();
            let keys = Keys::default();
            drop(Vault::create_new(&private.join("settings.sqlcipher"), &profile, &keys).unwrap());
            let policy = HistoryPolicy {
                enabled: true,
                ..Default::default()
            };
            let state = HistoryState::new(
                private.join("history.sqlcipher"),
                profile.clone(),
                "synthetic-not-used".into(),
            );
            *state.store.lock().unwrap() =
                HistoryStore::open(&state.path, &profile, &keys, policy, &state.clock).unwrap();
            Self {
                dir,
                state,
                host: Host::new(policy),
            }
        }
        fn generation(&self) -> u64 {
            match self
                .state
                .handle(&self.host, r#"{"kind":"list","offset":0,"limit":20}"#)
                .unwrap()
            {
                HistoryReply::Page { page } => page.status.generation,
                _ => panic!(),
            }
        }
        fn save(&self) -> (String, u64) {
            let identity = HistoryRevisionIdentity {
                session_id: uuid::Uuid::new_v4().to_string(),
                generation: 1,
                revision_id: 1,
            };
            let session = identity.clone();
            *self.host.revision.borrow_mut() = Some(CompletedHistoryRevision {
                identity,
                source: HistorySource::CapturedSpeech,
                revision_kind: HistoryRevisionKind::Original,
                source_revision: None,
                restored_from_history_id: None,
                completed_at_ms: self.state.clock.sample().unwrap().wall_ms,
                screenshot: false,
                text: "synthetic-host-history-marker-921745".into(),
            });
            let payload=serde_json::json!({"kind":"save_selected","session":session,"selection":"original","expected_generation":self.generation()}).to_string();
            match self.state.handle(&self.host, &payload).unwrap() {
                HistoryReply::Saved { id, status } => (id, status.generation),
                _ => panic!(),
            }
        }
    }
    #[test]
    fn privacy_epoch_cannot_be_reopened_across_serialized_suspension() {
        let dir = tempfile::tempdir().unwrap();
        let state = HistoryState::new(
            dir.path().join("history.sqlcipher"),
            "synthetic".into(),
            "unused".into(),
        );
        let old_epoch = state.epoch.load(Ordering::Acquire);
        // Pause the exact reopening boundary behind the same lock used by suspend.
        std::thread::scope(|scope| {
            let gate = state.privacy_gate.lock().unwrap();
            let pending = scope.spawn(|| state.reopen_at(old_epoch));
            state.suspended.store(true, Ordering::Release);
            state.close().unwrap();
            drop(gate);
            assert!(pending.join().unwrap().is_err());
        });
        assert!(state.suspended.load(Ordering::Acquire));
        state
            .reopen_at(state.epoch.load(Ordering::Acquire))
            .unwrap();
        state.suspend().unwrap();
        assert!(state.suspended.load(Ordering::Acquire));
    }
    #[test]
    fn privacy_suspend_requires_explicit_authorized_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let state = HistoryState::new(
            dir.path().join("history.sqlcipher"),
            uuid::Uuid::new_v4().to_string(),
            "unused".into(),
        );
        let host = Host::new(HistoryPolicy::default());
        let list = r#"{"kind":"list","offset":0,"limit":1}"#;
        assert!(state.handle(&host, list).is_ok());
        state.suspend().unwrap();
        assert!(state.handle(&host, list).err().unwrap().contains("privacy"));
        state.handle(&host, r#"{"kind":"dismiss"}"#).unwrap();
        assert!(state.handle(&host, list).is_err());
        host.allowed.set(false);
        assert!(state.handle(&host, r#"{"kind":"reopen"}"#).is_err());
        assert!(state.handle(&host, list).is_err());
        host.allowed.set(true);
        state.handle(&host, r#"{"kind":"reopen"}"#).unwrap();
        assert!(state.handle(&host, list).is_ok());
        assert!(!state.path.exists());
    }
    #[test]
    fn disabled_controller_creates_no_files_or_keychain_access_and_rejects_renderer_content() {
        let dir = tempfile::tempdir().unwrap();
        let state = HistoryState::new(
            dir.path().join("absent/history.sqlcipher"),
            uuid::Uuid::new_v4().to_string(),
            "synthetic-never-accessed".into(),
        );
        let host = Host::new(HistoryPolicy::default());
        match state
            .handle(&host, r#"{"kind":"list","offset":0,"limit":20}"#)
            .unwrap()
        {
            HistoryReply::Page { page } => assert!(!page.status.enabled),
            _ => panic!(),
        };
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        assert!(state
            .handle(
                &host,
                r#"{"kind":"delete_all","expected_generation":0,"text":"renderer injected"}"#
            )
            .is_err());
        assert!(state
            .handle(&host, &"x".repeat(MAX_REQUEST_BYTES + 1))
            .is_err());
    }
    #[test]
    fn native_selected_revision_saves_and_restores_data_only() {
        let f = Fixture::new();
        let (id, generation) = f.save();
        let payload=serde_json::json!({"kind":"restore_to_review","id":id,"expected_generation":generation}).to_string();
        assert!(matches!(
            f.state.handle(&f.host, &payload).unwrap(),
            HistoryReply::Restored {}
        ));
        let restored = f.host.restored.borrow();
        assert_eq!(
            restored.as_ref().unwrap().text,
            "synthetic-host-history-marker-921745"
        );
        assert_eq!(restored.as_ref().unwrap().history_id, id);
    }
    #[test]
    fn stale_root_authority_prevents_read_and_durable_actions() {
        let f = Fixture::new();
        let (id, generation) = f.save();
        f.host.allowed.set(false);
        for kind in ["read", "delete", "restore_to_review"] {
            assert!(f
                .state
                .handle(
                    &f.host,
                    &serde_json::json!({"kind":kind,"id":id,"expected_generation":generation})
                        .to_string()
                )
                .is_err());
        }
        f.host.allowed.set(true);
        assert_eq!(f.generation(), generation);
    }
    #[test]
    fn privacy_invalidation_rejects_old_read_export_restore_generations() {
        let f = Fixture::new();
        let (id, generation) = f.save();
        f.state.invalidate_views().unwrap();
        for kind in ["read", "restore_to_review"] {
            assert!(f
                .state
                .handle(
                    &f.host,
                    &serde_json::json!({"kind":kind,"id":id,"expected_generation":generation})
                        .to_string()
                )
                .is_err());
        }
        assert!(f.generation() > generation);
        f.state.close().unwrap();
        assert!(f.state.store.lock().unwrap().is_none());
    }
    #[test]
    fn explicit_native_selected_export_writes_only_selection_and_honors_cancel() {
        let mut f = Fixture::new();
        let (id, _) = f.save();
        let (_, generation) = f.save();
        let payload=serde_json::json!({"kind":"export_selected","ids":[id],"expected_generation":generation}).to_string();
        assert!(matches!(
            f.state.handle(&f.host, &payload).unwrap(),
            HistoryReply::Cancelled {}
        ));
        let path = f.dir.path().join("selected.json");
        f.host.destination = Some(path.clone());
        assert!(matches!(
            f.state.handle(&f.host, &payload).unwrap(),
            HistoryReply::Exported { count: 1 }
        ));
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["records"].as_array().unwrap().len(), 1);
        assert_eq!(value["records"][0]["summary"]["id"], id);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    #[test]
    fn export_cannot_overwrite_private_vault_and_failed_publish_cleans_temporary() {
        let mut f = Fixture::new();
        let (id, generation) = f.save();
        let payload=serde_json::json!({"kind":"export_selected","ids":[id],"expected_generation":generation}).to_string();
        let before = std::fs::read(&f.state.path).unwrap();
        f.host.destination = Some(f.state.path.clone());
        assert!(f.state.handle(&f.host, &payload).is_err());
        assert_eq!(std::fs::read(&f.state.path).unwrap(), before);
        let directory = f.dir.path().join("not-a-file");
        std::fs::create_dir(&directory).unwrap();
        f.host.destination = Some(directory);
        assert!(f.state.handle(&f.host, &payload).is_err());
        assert!(!std::fs::read_dir(f.dir.path()).unwrap().any(|entry| entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".jargon-history-export-")));
    }
    #[test]
    fn privacy_change_while_native_export_dialog_is_open_prevents_file_write() {
        struct Interrupted<'a> {
            host: &'a Host,
            state: &'a HistoryState,
        }
        impl HistoryHost for Interrupted<'_> {
            fn policy(&self) -> Result<HistoryPolicy, String> {
                self.host.policy()
            }
            fn commit<T>(
                &self,
                operation: impl FnOnce() -> Result<T, String>,
            ) -> Result<T, String> {
                self.host.commit(operation)
            }
            fn commit_selected<T>(
                &self,
                session: HistoryRevisionIdentity,
                selection: HistorySelection,
                operation: impl FnOnce(CompletedHistoryRevision) -> Result<T, String>,
            ) -> Result<T, String> {
                self.host.commit_selected(session, selection, operation)
            }
            fn commit_restore(
                &self,
                prepare: impl FnOnce() -> Result<RestoredHistoryDraft, String>,
            ) -> Result<(), String> {
                self.host.commit_restore(prepare)
            }
            fn choose_export_destination(&self) -> Result<Option<PathBuf>, String> {
                self.state.invalidate_views()?;
                self.host.choose_export_destination()
            }
        }
        let mut f = Fixture::new();
        let (id, generation) = f.save();
        let path = f.dir.path().join("cancelled.json");
        f.host.destination = Some(path.clone());
        let interrupted = Interrupted {
            host: &f.host,
            state: &f.state,
        };
        assert!(f.state.handle(&interrupted,&serde_json::json!({"kind":"export_selected","ids":[id],"expected_generation":generation}).to_string()).is_err());
        assert!(!path.exists());
    }
    #[test]
    fn late_view_invalidation_reports_committed_effect_but_suppresses_content() {
        struct Late<'a> {
            host: &'a Host,
            state: &'a HistoryState,
        }
        impl HistoryHost for Late<'_> {
            fn policy(&self) -> Result<HistoryPolicy, String> {
                self.host.policy()
            }
            fn commit<T>(
                &self,
                operation: impl FnOnce() -> Result<T, String>,
            ) -> Result<T, String> {
                let reply = self.host.commit(operation)?;
                self.state.invalidate_views()?;
                Ok(reply)
            }
            fn commit_selected<T>(
                &self,
                session: HistoryRevisionIdentity,
                selection: HistorySelection,
                operation: impl FnOnce(CompletedHistoryRevision) -> Result<T, String>,
            ) -> Result<T, String> {
                let reply = self.host.commit_selected(session, selection, operation)?;
                self.state.invalidate_views()?;
                Ok(reply)
            }
            fn commit_restore(
                &self,
                prepare: impl FnOnce() -> Result<RestoredHistoryDraft, String>,
            ) -> Result<(), String> {
                self.host.commit_restore(prepare)?;
                self.state.invalidate_views()
            }
            fn choose_export_destination(&self) -> Result<Option<PathBuf>, String> {
                self.host.choose_export_destination()
            }
        }
        let mut f = Fixture::new();
        let (id, generation) = f.save();
        let path = f.dir.path().join("committed.json");
        f.host.destination = Some(path.clone());
        let late = Late {
            host: &f.host,
            state: &f.state,
        };
        assert!(matches!(f.state.handle(&late, &serde_json::json!({"kind":"export_selected","ids":[id],"expected_generation":generation}).to_string()).unwrap(),
            HistoryReply::Committed { effect: HistoryEffect::Export }));
        assert!(path.exists());
        let generation = f.generation();
        assert!(matches!(f.state.handle(&late, &serde_json::json!({"kind":"restore_to_review","id":id,"expected_generation":generation}).to_string()).unwrap(),
            HistoryReply::Committed { effect: HistoryEffect::Restore }));
        assert!(f.host.restored.borrow().is_some());
        assert!(f
            .state
            .handle(&late, r#"{"kind":"list","offset":0,"limit":20}"#)
            .is_err());
    }
    #[test]
    fn actual_coordinator_original_mapped_proposed_edit_and_restored_revisions_round_trip() {
        use jargon_domain::dictation::{DictationCoordinator, MappingSummary};
        let f = Fixture::new();
        let mut c = DictationCoordinator::new();
        let key = c
            .begin(uuid::Uuid::new_v4().to_string(), "parakeet".into())
            .unwrap();
        c.loading(&key);
        c.arming(&key);
        c.recording(&key);
        c.stop(&key).unwrap();
        assert!(c.complete_mapped(
            &key,
            "original".into(),
            "mapped".into(),
            MappingSummary {
                applied_count: 1,
                version_ids: vec![],
                requires_review: false,
                notice: None,
            }
        ));
        let mut slot = f.state.store.lock().unwrap();
        let store = slot.as_mut().unwrap();
        let mut save = |revision: CompletedHistoryRevision| {
            let generation = store
                .maintain(f.host.policy, &f.state.clock)
                .unwrap()
                .generation;
            store
                .save_completed(&revision, generation, &f.state.clock, || true)
                .unwrap()
        };
        let key = c.snapshot().session.unwrap();
        let original = save(c.history_revision(&key, true).unwrap());
        let mapped = save(c.history_revision(&key, false).unwrap());
        assert_ne!(original.summary.id, mapped.summary.id);
        c.apply_composed(&key, "proposal".into(), false).unwrap();
        let key = c.snapshot().session.unwrap();
        let proposed = save(c.history_revision(&key, false).unwrap());
        assert_eq!(
            proposed.summary.revision_kind,
            HistoryRevisionKind::Proposed
        );
        c.edit(&key, "edited".into()).unwrap();
        let edited = save(
            c.history_revision(&c.snapshot().session.unwrap(), false)
                .unwrap(),
        );
        assert_eq!(edited.summary.revision_kind, HistoryRevisionKind::UserEdit);
        let generation = store
            .maintain(f.host.policy, &f.state.clock)
            .unwrap()
            .generation;
        let draft = store
            .restore_to_review(&edited.summary.id, generation, &f.state.clock)
            .unwrap();
        c.dismiss().unwrap();
        let key = c
            .begin_history_review(
                c.snapshot().generation,
                uuid::Uuid::new_v4().to_string(),
                draft,
            )
            .unwrap();
        let restored = store
            .save_completed(
                &c.history_revision(&key, false).unwrap(),
                generation,
                &f.state.clock,
                || true,
            )
            .unwrap();
        assert_eq!(restored.summary.source, HistorySource::RestoredHistory);
        assert_eq!(
            restored.summary.source_revision,
            Some(edited.summary.identity)
        );
        assert_eq!(
            restored.summary.restored_from_history_id,
            Some(edited.summary.id)
        );
        assert_eq!(restored.text, "edited");
    }

    #[test]
    fn updater_gate_closes_history_and_blocks_lazy_reopen() {
        let fixture = Fixture::new();
        let checkpoint = fixture.dir.path().join("update-history.sqlcipher");
        let mut guard = fixture.state.begin_update_maintenance().unwrap();
        let proof = guard
            .checkpoint(&checkpoint, fixture.host.policy, &AtomicBool::new(false))
            .unwrap()
            .unwrap();
        drop(guard);
        assert_eq!(proof.schema, jargon_vault::history::HISTORY_SCHEMA_VERSION);
        assert!(fixture.state.store.lock().unwrap().is_none());
        assert!(fixture.state.maintain(fixture.host.policy).is_err());
        fixture.state.end_update_maintenance().unwrap();
        assert!(!fixture.state.update_maintenance.load(Ordering::Acquire));
    }
}
