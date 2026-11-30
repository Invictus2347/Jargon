use super::*;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
pub const MAX_VAULT_BYTES: u64 = 64 * 1024 * 1024;
/// Native paths only. Never deserialize an installation target from IPC/journal data.
pub struct UpdateLayout {
    pub state_root: PathBuf,
    pub installed_app: PathBuf,
    pub personal: PathBuf,
    pub history: PathBuf,
}
impl UpdateLayout {
    pub fn checked(
        state_root: PathBuf,
        installed_app: PathBuf,
        personal: PathBuf,
        history: PathBuf,
    ) -> Result<Self> {
        private_directory(&state_root)?;
        let state_root = fs::canonicalize(state_root)?;
        let paths = [&installed_app, &personal, &history];
        for (index, path) in paths.iter().enumerate() {
            if !path.is_absolute()
                || path.starts_with(&state_root)
                || paths[..index]
                    .iter()
                    .any(|other| path.starts_with(other) || other.starts_with(path))
                || path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(UpdateError::UnsafePath);
            }
            let parent = path.parent().ok_or(UpdateError::UnsafePath)?;
            if !parent.is_dir() || fs::canonicalize(parent)? != parent {
                return Err(UpdateError::UnsafePath);
            }
            if let Ok(meta) = fs::symlink_metadata(path) {
                if meta.file_type().is_symlink()
                    || (index == 0 && !meta.is_dir())
                    || (index != 0 && !meta.is_file())
                {
                    return Err(UpdateError::UnsafePath);
                }
            }
        }
        Ok(Self {
            state_root,
            installed_app,
            personal,
            history,
        })
    }
    pub fn store(&self, kind: StoreKind) -> &Path {
        match kind {
            StoreKind::Personal => &self.personal,
            StoreKind::History => &self.history,
        }
    }
    pub fn digest(&self) -> String {
        sha256(
            format!(
                "{}\0{}\0{}\0{}",
                self.state_root.display(),
                self.installed_app.display(),
                self.personal.display(),
                self.history.display()
            )
            .as_bytes(),
        )
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreCheckpoint {
    pub kind: StoreKind,
    pub present: bool,
    pub checkpoint_digest: Option<String>,
    pub candidate_digest: Option<String>,
    pub previous_digest: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateJournal {
    pub schema_version: u32,
    pub token: String,
    pub layout_digest: String,
    pub phase: UpdatePhase,
    pub manifest_digest: String,
    pub manifest: ReleaseManifest,
    pub previous: BuildCompatibility,
    pub candidate_app_digest: String,
    pub previous_app_digest: String,
    pub stores: Vec<StoreCheckpoint>,
    pub helper_nonce: Option<String>,
}
pub struct UpdateTransaction {
    directory: PathBuf,
    pub journal: UpdateJournal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperOperation {
    Apply,
    Recover,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperRequest {
    pub schema_version: u32,
    pub token: String,
    pub nonce: String,
    pub layout_digest: String,
    pub operation: HelperOperation,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperReceipt {
    pub schema_version: u32,
    pub token: String,
    pub nonce: String,
    pub operation: HelperOperation,
    pub phase: UpdatePhase,
    pub journal_digest: String,
}
/// Native checkpoint adapter must hold the actual vault lock throughout snapshot + source hash.
pub struct VaultCheckpoint {
    pub source_digest: String,
    pub schema: u32,
}
fn app_identity(manifest: &ReleaseManifest) -> AppIdentity {
    AppIdentity {
        bundle_id: manifest.bundle_id.clone(),
        version: manifest.version.clone(),
        build: manifest.build,
        developer_team_id: manifest.developer_team_id.clone(),
        notarized: true,
    }
}
fn old_identity(journal: &UpdateJournal) -> AppIdentity {
    AppIdentity {
        bundle_id: BUNDLE_ID.into(),
        version: journal.previous.version.clone(),
        build: journal.previous.build,
        developer_team_id: journal.manifest.developer_team_id.clone(),
        notarized: true,
    }
}
fn move_durable(from: &Path, to: &Path) -> Result<()> {
    if fs::symlink_metadata(to).is_ok() {
        return Err(UpdateError::Conflict);
    }
    fs::rename(from, to)?;
    File::open(from.parent().ok_or(UpdateError::UnsafePath)?)?.sync_all()?;
    File::open(to.parent().ok_or(UpdateError::UnsafePath)?)?.sync_all()?;
    Ok(())
}
fn no_sidecars(vault: &Path) -> Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut name = vault.as_os_str().to_owned();
        name.push(suffix);
        if fs::symlink_metadata(Path::new(&name)).is_ok() {
            return Err(UpdateError::Conflict);
        }
    }
    Ok(())
}
fn required_space(manifest: &ReleaseManifest) -> Result<u64> {
    manifest
        .artifact_bytes
        .checked_add(manifest.expanded_bytes)
        .and_then(|n| n.checked_add(MAX_VAULT_BYTES * 8))
        .ok_or(UpdateError::TooLarge)
}
impl UpdateTransaction {
    #[allow(clippy::too_many_arguments)] // Native trust, cancellation and identity are separate capabilities.
    pub fn stage(
        layout: &UpdateLayout,
        envelope: &[u8],
        archive: &Path,
        trust: &UpdateTrust,
        current: BuildCompatibility,
        available_bytes: u64,
        cancel: &AtomicBool,
        verifier: &dyn AppVerifier,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        let manifest = verify_manifest(envelope, trust, &current)?;
        if available_bytes < required_space(&manifest)? {
            return Err(UpdateError::DiskFull);
        }
        let token = uuid::Uuid::new_v4().to_string();
        let directory = layout.state_root.join(&token);
        new_directory(&directory)?;
        let result = (|| {
            durable_file(&directory.join("release.json"), envelope)?;
            let bytes = copy_file(
                archive,
                &directory.join("artifact.tar.gz"),
                manifest.artifact_bytes,
                cancel,
            )?;
            if bytes != manifest.artifact_bytes
                || hash_file(
                    &directory.join("artifact.tar.gz"),
                    MAX_ARCHIVE_BYTES,
                    cancel,
                )? != manifest.artifact_sha256
            {
                return Err(UpdateError::HashMismatch);
            }
            extract_app(
                &directory.join("artifact.tar.gz"),
                &directory,
                manifest.expanded_bytes,
                cancel,
            )?;
            let candidate = directory.join("Jargon.app");
            verifier.verify(&candidate, &app_identity(&manifest))?;
            let previous_identity = AppIdentity {
                bundle_id: BUNDLE_ID.into(),
                version: current.version.clone(),
                build: current.build,
                developer_team_id: manifest.developer_team_id.clone(),
                notarized: true,
            };
            verifier.verify(&layout.installed_app, &previous_identity)?;
            let journal = UpdateJournal {
                schema_version: 1,
                token,
                layout_digest: layout.digest(),
                phase: UpdatePhase::Staged,
                manifest_digest: sha256(envelope),
                manifest,
                previous: current,
                candidate_app_digest: tree_hash(&candidate, cancel)?,
                previous_app_digest: tree_hash(&layout.installed_app, cancel)?,
                stores: vec![],
                helper_nonce: None,
            };
            let transaction = Self {
                directory: directory.clone(),
                journal,
            };
            transaction.persist()?;
            Ok(transaction)
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&directory);
        }
        result
    }
    pub fn load(layout: &UpdateLayout, token: &str) -> Result<Self> {
        if uuid::Uuid::parse_str(token).is_err() {
            return Err(UpdateError::UnsafePath);
        }
        let directory = layout.state_root.join(token);
        private_directory(&directory)?;
        let path = directory.join("journal.json");
        if regular(&path)?.len() > 65536 {
            return Err(UpdateError::TooLarge);
        }
        let journal: UpdateJournal = serde_json::from_reader(open_regular(&path)?)
            .map_err(|_| UpdateError::InvalidManifest)?;
        if journal.schema_version != 1
            || journal.token != token
            || journal.layout_digest != layout.digest()
        {
            return Err(UpdateError::Conflict);
        }
        Ok(Self { directory, journal })
    }
    fn persist(&self) -> Result<()> {
        durable_file(
            &self.directory.join("journal.json"),
            &serde_json::to_vec(&self.journal).map_err(|_| UpdateError::InvalidManifest)?,
        )
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn preview(&self) -> UpdatePreview {
        let notice = match self.journal.phase {
            UpdatePhase::Staged => {
                "Signatures and compatibility checked. Prepare an encrypted recovery checkpoint before Apply."
            }
            UpdatePhase::Checkpointed => {
                "Both encrypted stores are checkpointed and paused. Apply uses the signed helper; Cancel resumes normal use."
            }
            UpdatePhase::Applying | UpdatePhase::Recovering => {
                "Transaction interrupted or running. Inspect recovery; do not delete staging or preserved data."
            }
            UpdatePhase::AwaitingHealth => {
                "Files were replaced; the new build has not yet confirmed vault health. This is not a completed update."
            }
            UpdatePhase::Healthy => {
                "The new build confirmed compatible vault health. Previous app/data remain available for explicit recovery."
            }
            UpdatePhase::RolledBack => {
                "Previous app/data restored. Failed or newer data is retained separately; nothing was silently discarded."
            }
        };
        UpdatePreview {
            token: self.journal.token.clone(),
            version: self.journal.manifest.version.clone(),
            build: self.journal.manifest.build,
            phase: self.journal.phase,
            stores: self.journal.manifest.stores.clone(),
            rollback_build: self.journal.previous.build,
            signed_manifest: true,
            app_identity_verified: true,
            notice: notice.into(),
        }
    }
    fn store_file(&self, kind: StoreKind, role: &str) -> PathBuf {
        self.directory
            .join(format!("{role}-{}.sqlcipher", kind.name()))
    }
    /// Native adapter must serialize both stores for the whole callback sequence. A missing
    /// history is explicitly recorded; it must not appear unnoticed before Apply.
    pub fn checkpoint(
        &mut self,
        layout: &UpdateLayout,
        cancel: &AtomicBool,
        mut backup: impl FnMut(StoreKind, &Path) -> Result<Option<VaultCheckpoint>>,
        mut migrate: impl FnMut(StoreKind, &Path, u32) -> Result<u32>,
    ) -> Result<()> {
        if self.journal.phase != UpdatePhase::Staged {
            return Err(UpdateError::Conflict);
        }
        check_cancel(cancel)?;
        let mut stores = vec![];
        for kind in StoreKind::ALL {
            let checkpoint = self.store_file(kind, "checkpoint");
            let candidate = self.store_file(kind, "candidate");
            let proof = backup(kind, &checkpoint)?;
            let Some(proof) = proof else {
                if fs::symlink_metadata(layout.store(kind)).is_ok() || checkpoint.exists() {
                    return Err(UpdateError::Conflict);
                }
                stores.push(StoreCheckpoint {
                    kind,
                    present: false,
                    checkpoint_digest: None,
                    candidate_digest: None,
                    previous_digest: None,
                });
                continue;
            };
            let previous = self
                .journal
                .previous
                .stores
                .iter()
                .find(|s| s.kind == kind)
                .ok_or(UpdateError::IncompatibleSchema)?;
            let plan = self
                .journal
                .manifest
                .stores
                .iter()
                .find(|s| s.kind == kind)
                .ok_or(UpdateError::IncompatibleSchema)?;
            if proof.schema != previous.active_schema {
                return Err(UpdateError::IncompatibleSchema);
            }
            let outcome = (|| {
                copy_file(&checkpoint, &candidate, MAX_VAULT_BYTES, cancel)?;
                if migrate(kind, &candidate, plan.target_schema)? != plan.target_schema {
                    return Err(UpdateError::IncompatibleSchema);
                }
                no_sidecars(&candidate)?;
                no_sidecars(&checkpoint)?;
                if hash_file(layout.store(kind), MAX_VAULT_BYTES, cancel)? != proof.source_digest {
                    return Err(UpdateError::Conflict);
                }
                Ok(StoreCheckpoint {
                    kind,
                    present: true,
                    previous_digest: Some(proof.source_digest),
                    checkpoint_digest: Some(hash_file(&checkpoint, MAX_VAULT_BYTES, cancel)?),
                    candidate_digest: Some(hash_file(&candidate, MAX_VAULT_BYTES, cancel)?),
                })
            })();
            if outcome.is_err() {
                let _ = fs::remove_file(candidate);
            }
            stores.push(outcome?);
        }
        self.journal.stores = stores;
        self.journal.phase = UpdatePhase::Checkpointed;
        self.persist()
    }
    fn validate_stores(&self) -> Result<()> {
        if self.journal.stores.len() != 2
            || StoreKind::ALL.iter().any(|kind| {
                self.journal
                    .stores
                    .iter()
                    .filter(|s| s.kind == *kind)
                    .count()
                    != 1
            })
        {
            return Err(UpdateError::Conflict);
        }
        for store in &self.journal.stores {
            if store.present
                != (store.previous_digest.is_some()
                    && store.candidate_digest.is_some()
                    && store.checkpoint_digest.is_some())
            {
                return Err(UpdateError::Conflict);
            }
        }
        Ok(())
    }
    pub fn handoff(
        &mut self,
        operation: HelperOperation,
        trust: &UpdateTrust,
    ) -> Result<HelperRequest> {
        if !trust.helper_admitted {
            return Err(UpdateError::Unavailable);
        }
        match operation {
            HelperOperation::Apply if self.journal.phase != UpdatePhase::Checkpointed => {
                return Err(UpdateError::Conflict)
            }
            HelperOperation::Recover
                if matches!(
                    self.journal.phase,
                    UpdatePhase::Staged | UpdatePhase::Checkpointed
                ) =>
            {
                return Err(UpdateError::Conflict)
            }
            _ => {}
        }
        let nonce = uuid::Uuid::new_v4().to_string();
        self.journal.helper_nonce = Some(nonce.clone());
        self.persist()?;
        Ok(HelperRequest {
            schema_version: 1,
            token: self.journal.token.clone(),
            nonce,
            layout_digest: self.journal.layout_digest.clone(),
            operation,
        })
    }
    pub fn verify_release(&self, trust: &UpdateTrust) -> Result<()> {
        let path = self.directory.join("release.json");
        if regular(&path)?.len() > 65536 {
            return Err(UpdateError::TooLarge);
        }
        let bytes = fs::read(path)?;
        if sha256(&bytes) != self.journal.manifest_digest {
            return Err(UpdateError::HashMismatch);
        }
        let checked = verify_manifest(&bytes, trust, &self.journal.previous)?;
        if serde_json::to_vec(&checked).map_err(|_| UpdateError::InvalidManifest)?
            != serde_json::to_vec(&self.journal.manifest)
                .map_err(|_| UpdateError::InvalidManifest)?
        {
            return Err(UpdateError::HashMismatch);
        }
        Ok(())
    }
    /// Signed helper entry. Caller must have exited the app/closed all vault handles; no implicit retry.
    /// Fault hook is for deterministic fixture crash points, not executable configuration.
    pub fn run_helper(
        &mut self,
        layout: &UpdateLayout,
        request: &HelperRequest,
        trust: &UpdateTrust,
        cancel: &AtomicBool,
        verifier: &dyn AppVerifier,
        step: &dyn Fn(&str) -> Result<()>,
    ) -> Result<HelperReceipt> {
        if !trust.helper_admitted
            || request.schema_version != 1
            || request.token != self.journal.token
            || request.layout_digest != layout.digest()
            || self.journal.helper_nonce.as_ref() != Some(&request.nonce)
        {
            return Err(UpdateError::HelperRejected);
        }
        self.verify_release(trust)?;
        self.journal.helper_nonce = None;
        self.persist()?;
        match request.operation {
            HelperOperation::Apply => self.apply(layout, cancel, verifier, step)?,
            HelperOperation::Recover => self.recover(layout, cancel, verifier, step)?,
        }
        let journal_digest = sha256(&fs::read(self.directory.join("journal.json"))?);
        Ok(HelperReceipt {
            schema_version: 1,
            token: request.token.clone(),
            nonce: request.nonce.clone(),
            operation: request.operation,
            phase: self.journal.phase,
            journal_digest,
        })
    }
    pub fn verify_receipt(&self, request: &HelperRequest, receipt: &HelperReceipt) -> Result<()> {
        if receipt.schema_version != 1
            || receipt.token != request.token
            || receipt.nonce != request.nonce
            || receipt.operation != request.operation
            || receipt.phase != self.journal.phase
            || receipt.journal_digest != sha256(&fs::read(self.directory.join("journal.json"))?)
        {
            return Err(UpdateError::HelperRejected);
        }
        Ok(())
    }
    fn apply(
        &mut self,
        layout: &UpdateLayout,
        cancel: &AtomicBool,
        verifier: &dyn AppVerifier,
        step: &dyn Fn(&str) -> Result<()>,
    ) -> Result<()> {
        if self.journal.phase != UpdatePhase::Checkpointed {
            return Err(UpdateError::Conflict);
        }
        check_cancel(cancel)?;
        self.validate_stores()?;
        let candidate = self.directory.join("Jargon.app");
        if tree_hash(&layout.installed_app, cancel)? != self.journal.previous_app_digest
            || tree_hash(&candidate, cancel)? != self.journal.candidate_app_digest
        {
            return Err(UpdateError::HashMismatch);
        }
        for store in &self.journal.stores {
            let path = layout.store(store.kind);
            no_sidecars(path)?;
            if !store.present {
                if fs::symlink_metadata(path).is_ok() {
                    return Err(UpdateError::Conflict);
                }
                continue;
            }
            for (path, digest) in [
                (path.to_owned(), &store.previous_digest),
                (
                    self.store_file(store.kind, "candidate"),
                    &store.candidate_digest,
                ),
                (
                    self.store_file(store.kind, "checkpoint"),
                    &store.checkpoint_digest,
                ),
            ] {
                no_sidecars(&path)?;
                if hash_file(&path, MAX_VAULT_BYTES, cancel)?
                    != *digest.as_ref().ok_or(UpdateError::Conflict)?
                {
                    return Err(UpdateError::HashMismatch);
                }
            }
        }
        verifier.verify(&layout.installed_app, &old_identity(&self.journal))?;
        verifier.verify(&candidate, &app_identity(&self.journal.manifest))?;
        self.journal.phase = UpdatePhase::Applying;
        self.persist()?;
        step("before_app_save")?;
        move_durable(&layout.installed_app, &self.directory.join("previous.app"))?;
        step("app_saved")?;
        move_durable(&candidate, &layout.installed_app)?;
        step("app_replaced")?;
        for store in &self.journal.stores {
            if !store.present {
                continue;
            }
            move_durable(
                layout.store(store.kind),
                &self.store_file(store.kind, "previous"),
            )?;
            step(&format!("{}_saved", store.kind.name()))?;
            move_durable(
                &self.store_file(store.kind, "candidate"),
                layout.store(store.kind),
            )?;
            step(&format!("{}_replaced", store.kind.name()))?;
        }
        self.journal.phase = UpdatePhase::AwaitingHealth;
        self.persist()?;
        step("awaiting_health")?;
        Ok(())
    }
    pub fn acknowledge_health(
        &mut self,
        layout: &UpdateLayout,
        installed: &AppIdentity,
        opened_stores: &[(StoreKind, Option<u32>)],
        verifier: &dyn AppVerifier,
        cancel: &AtomicBool,
    ) -> Result<()> {
        if self.journal.phase != UpdatePhase::AwaitingHealth
            || installed.build != self.journal.manifest.build
            || installed.version != self.journal.manifest.version
        {
            return Err(UpdateError::IncompatibleSchema);
        }
        self.validate_stores()?;
        if opened_stores.len() != 2 {
            return Err(UpdateError::IncompatibleSchema);
        }
        for store in &self.journal.stores {
            let plan = self
                .journal
                .manifest
                .stores
                .iter()
                .find(|s| s.kind == store.kind)
                .ok_or(UpdateError::IncompatibleSchema)?;
            let expected = if store.present {
                Some(plan.target_schema)
            } else {
                None
            };
            if opened_stores
                .iter()
                .filter(|(kind, schema)| *kind == store.kind && *schema == expected)
                .count()
                != 1
                || (!store.present && fs::symlink_metadata(layout.store(store.kind)).is_ok())
            {
                return Err(UpdateError::IncompatibleSchema);
            }
        }
        verifier.verify(&layout.installed_app, &app_identity(&self.journal.manifest))?;
        if tree_hash(&layout.installed_app, cancel)? != self.journal.candidate_app_digest {
            return Err(UpdateError::HashMismatch);
        }
        self.journal.phase = UpdatePhase::Healthy;
        self.persist()?;
        Ok(())
    }
    fn recover(
        &mut self,
        layout: &UpdateLayout,
        cancel: &AtomicBool,
        verifier: &dyn AppVerifier,
        step: &dyn Fn(&str) -> Result<()>,
    ) -> Result<()> {
        if !matches!(
            self.journal.phase,
            UpdatePhase::Applying
                | UpdatePhase::AwaitingHealth
                | UpdatePhase::Healthy
                | UpdatePhase::Recovering
                | UpdatePhase::RolledBack
        ) {
            return Err(UpdateError::Conflict);
        }
        if self.journal.previous.build < self.journal.manifest.rollback_min_build
            || self
                .journal
                .previous
                .stores
                .iter()
                .any(|s| s.active_schema < s.schema_min || s.active_schema > s.schema_max)
        {
            return Err(UpdateError::IncompatibleSchema);
        }
        self.validate_stores()?;
        check_cancel(cancel)?;
        let old_app = self.directory.join("previous.app");
        let keep_app = self.directory.join("failed.app");
        let app_already = !old_app.exists()
            && layout.installed_app.exists()
            && tree_hash(&layout.installed_app, cancel)? == self.journal.previous_app_digest;
        if !app_already {
            if tree_hash(&old_app, cancel)? != self.journal.previous_app_digest {
                return Err(UpdateError::HashMismatch);
            }
            verifier.verify(&old_app, &old_identity(&self.journal))?;
            if layout.installed_app.exists() && keep_app.exists() {
                return Err(UpdateError::Conflict);
            }
        } else {
            verifier.verify(&layout.installed_app, &old_identity(&self.journal))?;
        }
        // Validate ALL old sources before moving any app or store. Preserve post-update
        // data even if its schema/content differs; the previous binary only opens old data.
        let mut restore = vec![];
        for store in &self.journal.stores {
            let active = layout.store(store.kind);
            no_sidecars(active)?;
            let old = self.store_file(store.kind, "previous");
            let keep = self.store_file(store.kind, "failed");
            if !store.present {
                if old.exists() {
                    return Err(UpdateError::Conflict);
                }
                if active.exists() && keep.exists() {
                    return Err(UpdateError::Conflict);
                }
                restore.push((store.kind, active.exists(), false));
                continue;
            }
            let expected = store
                .previous_digest
                .as_ref()
                .ok_or(UpdateError::Conflict)?;
            let already = !old.exists()
                && active.exists()
                && hash_file(active, MAX_VAULT_BYTES, cancel)? == *expected;
            if !already {
                no_sidecars(&old)?;
                if hash_file(&old, MAX_VAULT_BYTES, cancel)? != *expected {
                    return Err(UpdateError::HashMismatch);
                }
                if active.exists() && keep.exists() {
                    return Err(UpdateError::Conflict);
                }
            }
            restore.push((store.kind, !already, true));
        }
        self.journal.phase = UpdatePhase::Recovering;
        self.persist()?;
        if !app_already {
            if layout.installed_app.exists() {
                move_durable(&layout.installed_app, &keep_app)?;
            }
            step("failed_app_preserved")?;
            move_durable(&old_app, &layout.installed_app)?;
            step("previous_app_restored")?;
        }
        for (kind, needs_restore, was_present) in restore {
            if !needs_restore {
                continue;
            }
            let active = layout.store(kind);
            if active.exists() {
                move_durable(active, &self.store_file(kind, "failed"))?;
            }
            step(&format!("failed_{}_preserved", kind.name()))?;
            if was_present {
                move_durable(&self.store_file(kind, "previous"), active)?;
            }
            step(&format!("previous_{}_restored", kind.name()))?;
        }
        self.journal.phase = UpdatePhase::RolledBack;
        self.persist()
    }
}
