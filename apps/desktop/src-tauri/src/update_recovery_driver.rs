//! Native platform driver: actual settings/history maintenance, signed helper handoff.
use jargon_domain::update_recovery::*;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use tauri::Manager;
const PROFILE: &str = "9f00af83-4419-461e-8e62-ce09d1cdbf49";
pub(crate) struct PlatformUpdateDriver {
    app: tauri::AppHandle,
    layout: UpdateLayout,
    trust: UpdateTrust,
    verifier: MacAppVerifier,
    maintenance: Option<crate::runtime::RuntimeReservation>,
    _store_process: std::sync::Arc<StoreProcessLease>,
}
impl PlatformUpdateDriver {
    pub(crate) fn new(
        app: tauri::AppHandle,
        app_data: PathBuf,
        installed_bundle: PathBuf,
        store_process: std::sync::Arc<StoreProcessLease>,
    ) -> Result<Self> {
        if installed_bundle.extension().and_then(|n| n.to_str()) != Some("app") {
            return Err(UpdateError::Unavailable);
        }
        std::fs::create_dir_all(&app_data)?;
        let app_data = std::fs::canonicalize(app_data)?;
        if app_data != std::fs::canonicalize(native_app_data()?)? {
            return Err(UpdateError::UnsafePath);
        }
        private_directory(&app_data)?;
        for directory in [
            app_data.join("updates"),
            app_data.join("updates/inbox"),
            app_data.join("vault"),
        ] {
            if !directory.exists() {
                new_directory(&directory)?;
            }
            private_directory(&directory)?;
        }
        let layout = UpdateLayout::checked(
            app_data.join("updates"),
            installed_bundle,
            app_data.join("vault/personal.db"),
            app_data.join("vault/history.sqlcipher"),
        )?;
        admit_installation(&layout)?;
        Ok(Self {
            app,
            layout,
            trust: production_update_trust(),
            verifier: MacAppVerifier,
            maintenance: None,
            _store_process: store_process,
        })
    }
    fn reserve(&mut self) -> Result<()> {
        if self.maintenance.is_none() {
            self.maintenance = Some(
                self.app
                    .state::<crate::runtime::Runtime>()
                    .reserve_maintenance()
                    .map_err(|_| UpdateError::Conflict)?,
            );
        }
        Ok(())
    }
    fn close_both(&mut self) -> Result<()> {
        self.reserve()?;
        let settings = self.app.state::<crate::settings::SettingsState>();
        let history = self.app.state::<crate::history::HistoryState>();
        let mut personal = settings
            .begin_update_maintenance()
            .map_err(|_| UpdateError::StoreUnavailable)?;
        let mut journal = history
            .begin_update_maintenance()
            .map_err(|_| UpdateError::StoreUnavailable)?;
        personal.close();
        journal.close();
        Ok(())
    }
}
fn available_space(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path =
        std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| UpdateError::UnsafePath)?;
    let mut information = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `path` is a NUL-terminated C string and `information` writable storage, both live.
    if unsafe { libc::statvfs(path.as_ptr(), information.as_mut_ptr()) } != 0 {
        return Err(UpdateError::Io);
    }
    // SAFETY: `statvfs` returned 0, so it filled `information`.
    let information = unsafe { information.assume_init() };
    (information.f_bavail as u64)
        .checked_mul(information.f_frsize)
        .ok_or(UpdateError::TooLarge)
}
impl NativeUpdateDriver for PlatformUpdateDriver {
    fn layout(&self) -> &UpdateLayout {
        &self.layout
    }
    fn trust(&self) -> &UpdateTrust {
        &self.trust
    }
    fn current(&self) -> BuildCompatibility {
        current_build()
    }
    fn verifier(&self) -> &dyn AppVerifier {
        &self.verifier
    }
    fn resume_stores(&mut self) -> Result<()> {
        // No helper is running when this is called. It is cancelled/joined first on error.
        let history = self.app.state::<crate::history::HistoryState>();
        let settings = self.app.state::<crate::settings::SettingsState>();
        let a = history.end_update_maintenance();
        let b = settings.end_update_maintenance();
        self.maintenance.take();
        a.and(b).map_err(|_| UpdateError::StoreUnavailable)
    }
    fn read_offline_release(&mut self, cancel: &AtomicBool) -> Result<OfflineRelease> {
        read_offline_inbox(
            &self.layout.state_root.join("inbox"),
            available_space(&self.layout.state_root)?,
            cancel,
        )
    }
    fn checkpoint_all(
        &mut self,
        transaction: &mut UpdateTransaction,
        cancel: &AtomicBool,
    ) -> Result<()> {
        self.reserve()?;
        let outcome = (|| {
            check_cancel(cancel)?;
            if available_space(&self.layout.state_root)? < MAX_VAULT_BYTES * 4 {
                return Err(UpdateError::DiskFull);
            }
            let settings = self.app.state::<crate::settings::SettingsState>();
            let history = self.app.state::<crate::history::HistoryState>();
            let mut personal = settings
                .begin_update_maintenance()
                .map_err(|_| UpdateError::StoreUnavailable)?;
            let policy = crate::runtime::history::policy_from_preferences(&personal.preferences())
                .map_err(|_| UpdateError::StoreUnavailable)?;
            let mut history = history
                .begin_update_maintenance()
                .map_err(|_| UpdateError::StoreUnavailable)?;
            let keys = jargon_vault::KeychainStore::new("com.jargon.desktop.vault")
                .map_err(|_| UpdateError::StoreUnavailable)?;
            transaction.checkpoint(
                &self.layout,
                cancel,
                |kind, destination| match kind {
                    StoreKind::Personal => personal
                        .checkpoint(destination, cancel)
                        .map_err(|_| UpdateError::StoreUnavailable),
                    StoreKind::History => history
                        .checkpoint(destination, policy, cancel)
                        .map_err(|_| UpdateError::StoreUnavailable),
                },
                |kind, candidate, target| {
                    check_cancel(cancel)?;
                    // This binary never guesses a future schema or runs an unreviewed migration.
                    match kind {
                        StoreKind::Personal => {
                            if target != jargon_vault::SCHEMA_VERSION {
                                return Err(UpdateError::IncompatibleSchema);
                            }
                            drop(
                                jargon_vault::Vault::open(candidate, PROFILE, &keys)
                                    .map_err(|_| UpdateError::StoreUnavailable)?,
                            );
                            Ok(jargon_vault::SCHEMA_VERSION)
                        }
                        StoreKind::History => {
                            if target != jargon_vault::history::HISTORY_SCHEMA_VERSION {
                                return Err(UpdateError::IncompatibleSchema);
                            }
                            let store = jargon_vault::history::HistoryStore::open(
                                candidate,
                                PROFILE,
                                &keys,
                                policy,
                                &jargon_vault::history::SystemHistoryClock::default(),
                            )
                            .map_err(|_| UpdateError::StoreUnavailable)?
                            .ok_or(UpdateError::StoreUnavailable)?;
                            let version = store
                                .schema_version()
                                .map_err(|_| UpdateError::StoreUnavailable)?;
                            drop(store);
                            Ok(version)
                        }
                    }
                },
            )
        })();
        if outcome.is_err() {
            let _ = self.resume_stores();
        }
        outcome
    }
    fn run_closed_helper(
        &mut self,
        transaction: &mut UpdateTransaction,
        request: &HelperRequest,
        cancel: &AtomicBool,
    ) -> Result<HelperReceipt> {
        let result = (|| {
            self.close_both()?;
            check_cancel(cancel)?;
            let parent = std::process::id();
            let mut helper = HelperChild::spawn(&self.layout, request, &self.trust, parent)?;
            helper.wait_ready(&self.layout, request, parent, cancel)?;
            // Ready means signature/transaction admission only. Helper will not touch
            // installed files until this process actually exits. If exit is prevented,
            // timeout drops/kills the helper and the stores can safely be resumed.
            self.app.exit(0);
            let receipt = helper.wait_receipt(&self.layout, request)?;
            *transaction = UpdateTransaction::load(&self.layout, &request.token)?;
            transaction.verify_receipt(request, &receipt)?;
            Ok(receipt)
        })();
        // This executes only if the process did not exit. HelperChild was joined or
        // killed before this point; no replacement is left racing the reopened stores.
        if result.is_err() {
            let _ = self.resume_stores();
        }
        result
    }
    fn opened_store_schemas(&mut self) -> Result<Vec<(StoreKind, Option<u32>)>> {
        let settings = self.app.state::<crate::settings::SettingsState>();
        let personal = settings
            .with_vault(|_| Ok(jargon_vault::SCHEMA_VERSION))
            .map_err(|_| UpdateError::StoreUnavailable)?;
        let policy = crate::runtime::history::policy_from_preferences(
            &settings
                .snapshot()
                .map_err(|_| UpdateError::StoreUnavailable)?
                .preferences,
        )
        .map_err(|_| UpdateError::StoreUnavailable)?;
        let history = self
            .app
            .state::<crate::history::HistoryState>()
            .schema_for_update_health(policy)
            .map_err(|_| UpdateError::StoreUnavailable)?;
        Ok(vec![
            (StoreKind::Personal, Some(personal)),
            (StoreKind::History, history),
        ])
    }
}
