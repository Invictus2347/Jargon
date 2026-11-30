//! Complete native transaction backend. The platform driver is deliberately not
//! constructed by production until signed helper packaging and trust are admitted.
use super::*;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
pub struct OfflineRelease {
    pub envelope: Vec<u8>,
    pub archive: PathBuf,
    pub available_bytes: u64,
}
/// All methods are native-only. Renderer input cannot implement this interface.
/// checkpoint_all must hold exclusive control of BOTH stores for the entire call;
/// run_closed_helper must close both handles, verify the packaged helper, hand it
/// the one-use request, then verify its receipt and restart using verified identity.
pub trait NativeUpdateDriver: Send {
    fn layout(&self) -> &UpdateLayout;
    fn resume_stores(&mut self) -> Result<()> {
        Ok(())
    }
    fn opened_store_schemas(&mut self) -> Result<Vec<(StoreKind, Option<u32>)>> {
        Err(UpdateError::Unavailable)
    }
    fn trust(&self) -> &UpdateTrust;
    fn current(&self) -> BuildCompatibility;
    fn verifier(&self) -> &dyn AppVerifier;
    fn read_offline_release(&mut self, cancel: &AtomicBool) -> Result<OfflineRelease>;
    fn checkpoint_all(
        &mut self,
        transaction: &mut UpdateTransaction,
        cancel: &AtomicBool,
    ) -> Result<()>;
    fn run_closed_helper(
        &mut self,
        transaction: &mut UpdateTransaction,
        request: &HelperRequest,
        cancel: &AtomicBool,
    ) -> Result<HelperReceipt>;
}
pub struct TransactionBackend<D: NativeUpdateDriver> {
    driver: D,
    transaction: Option<UpdateTransaction>,
}
impl<D: NativeUpdateDriver> TransactionBackend<D> {
    pub fn new(driver: D) -> Self {
        Self {
            driver,
            transaction: None,
        }
    }
    pub fn resume(driver: D, token: &str) -> Result<Self> {
        let transaction = UpdateTransaction::load(driver.layout(), token)?;
        transaction.verify_release(driver.trust())?;
        Ok(Self {
            driver,
            transaction: Some(transaction),
        })
    }
}
impl<D: NativeUpdateDriver> UpdateBackend for TransactionBackend<D> {
    fn qualified(&self) -> bool {
        let trust = self.driver.trust();
        trust.helper_admitted
            && trust.developer_team_id.is_some()
            && trust.keys.iter().any(|key| !key.revoked)
    }
    fn preview(&self) -> Option<UpdatePreview> {
        self.transaction.as_ref().map(UpdateTransaction::preview)
    }
    fn startup_health(&mut self) -> Result<()> {
        let Some(transaction) = self.transaction.as_mut() else {
            return Ok(());
        };
        if transaction.journal.phase != UpdatePhase::AwaitingHealth {
            return Ok(());
        }
        let opened = self.driver.opened_store_schemas()?;
        let current = self.driver.current();
        let identity = AppIdentity {
            bundle_id: BUNDLE_ID.into(),
            version: current.version,
            build: current.build,
            developer_team_id: self
                .driver
                .trust()
                .developer_team_id
                .clone()
                .ok_or(UpdateError::Unavailable)?,
            notarized: true,
        };
        transaction.acknowledge_health(
            self.driver.layout(),
            &identity,
            &opened,
            self.driver.verifier(),
            &AtomicBool::new(false),
        )
    }
    fn execute(&mut self, command: &UpdateCommand, cancel: &AtomicBool) -> Result<()> {
        check_cancel(cancel)?;
        if !self.qualified() {
            return Err(UpdateError::Unavailable);
        }
        match command {
            UpdateCommand::Get {} => Ok(()),
            UpdateCommand::Cancel {} => {
                if self.transaction.as_ref().is_some_and(|t| {
                    !matches!(
                        t.journal.phase,
                        UpdatePhase::Staged
                            | UpdatePhase::Checkpointed
                            | UpdatePhase::RolledBack
                            | UpdatePhase::Healthy
                    )
                }) {
                    return Err(UpdateError::RecoveryRequired);
                }
                self.driver.resume_stores()?;
                if let Some(transaction) = &self.transaction {
                    clear_active(self.driver.layout(), &transaction.journal.token)?;
                }
                self.transaction = None;
                Ok(())
            }
            UpdateCommand::StageOffline {} => {
                if self.transaction.as_ref().is_some_and(|t| {
                    !matches!(
                        t.journal.phase,
                        UpdatePhase::Staged
                            | UpdatePhase::Checkpointed
                            | UpdatePhase::RolledBack
                            | UpdatePhase::Healthy
                    )
                }) {
                    return Err(UpdateError::RecoveryRequired);
                }
                self.driver.resume_stores()?;
                let release = self.driver.read_offline_release(cancel)?;
                let staged = UpdateTransaction::stage(
                    self.driver.layout(),
                    &release.envelope,
                    &release.archive,
                    self.driver.trust(),
                    self.driver.current(),
                    release.available_bytes,
                    cancel,
                    self.driver.verifier(),
                )?;
                record_active(self.driver.layout(), &staged.journal.token)?;
                self.transaction = Some(staged);
                Ok(())
            }
            UpdateCommand::PrepareCheckpoint { token } => {
                let transaction = self
                    .transaction
                    .as_mut()
                    .filter(|t| t.journal.token == *token)
                    .ok_or(UpdateError::Conflict)?;
                self.driver.checkpoint_all(transaction, cancel)
            }
            UpdateCommand::Apply { token } | UpdateCommand::Recover { token } => {
                let transaction = self
                    .transaction
                    .as_mut()
                    .filter(|t| t.journal.token == *token)
                    .ok_or(UpdateError::Conflict)?;
                let operation = if matches!(command, UpdateCommand::Apply { .. }) {
                    HelperOperation::Apply
                } else {
                    HelperOperation::Recover
                };
                let request = transaction.handoff(operation, self.driver.trust())?;
                let receipt = self
                    .driver
                    .run_closed_helper(transaction, &request, cancel)?;
                // Helper changes the journal in a separate process. Reload only from
                // the native pinned layout and reverify the one-use receipt.
                *transaction = UpdateTransaction::load(self.driver.layout(), token)?;
                transaction.verify_receipt(&request, &receipt)
            }
        }
    }
}
/// Fixed offline import names; caller supplies its private app-data inbox, never IPC paths.
pub fn read_offline_inbox(
    inbox: &Path,
    available_bytes: u64,
    cancel: &AtomicBool,
) -> Result<OfflineRelease> {
    private_directory(inbox)?;
    check_cancel(cancel)?;
    let manifest = inbox.join("release.json");
    if regular(&manifest)?.len() > 65536 {
        return Err(UpdateError::TooLarge);
    }
    let mut envelope = vec![];
    std::io::Read::read_to_end(
        &mut std::io::Read::take(open_regular(&manifest)?, 65537),
        &mut envelope,
    )?;
    if envelope.len() > 65536 {
        return Err(UpdateError::TooLarge);
    }
    Ok(OfflineRelease {
        envelope,
        archive: inbox.join("artifact.tar.gz"),
        available_bytes,
    })
}
