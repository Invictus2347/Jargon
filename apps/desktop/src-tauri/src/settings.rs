//! Encrypted settings facade. Failed vault access never silently replaces a profile.
use jargon_vault::{KeyStore, KeychainStore, Preferences, Vault};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tauri::{Emitter, Manager};
#[derive(Clone)]
pub struct SettingsState {
    inner: Arc<Mutex<SettingsInner>>,
    path: PathBuf,
    open_gate: Arc<Mutex<()>>,
}
struct SettingsInner {
    vault: Option<Vault>,
    update_maintenance: bool,
    preferences: Preferences,
    revision: u64,
    error: Option<String>,
}
#[derive(Clone, Serialize)]
pub struct SettingsSnapshot {
    pub preferences: Preferences,
    pub revision: u64,
    pub persistent: bool,
    pub error: Option<String>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum SettingsCommand {
    Get {},
    Save {
        expected_revision: u64,
        preferences: Box<Preferences>,
    },
    Reopen {},
    Backup {},
    Restore {},
    Reset {},
}
impl SettingsState {
    pub fn new(path: PathBuf) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SettingsInner {
                vault: None,
                update_maintenance: false,
                preferences: Preferences::default(),
                revision: 0,
                error: Some("Opening encrypted settings…".into()),
            })),
            path,
            open_gate: Arc::new(Mutex::new(())),
        }
    }
    pub fn open(&self) -> Result<(), String> {
        let _opening = self
            .open_gate
            .try_lock()
            .map_err(|_| "Encrypted settings are already opening.")?;
        if self
            .inner
            .lock()
            .map_err(|_| "Settings unavailable.")?
            .update_maintenance
        {
            return Err("Encrypted settings are paused for update recovery.".into());
        }
        if self
            .inner
            .lock()
            .map_err(|_| "Settings unavailable.")?
            .vault
            .is_some()
        {
            return Ok(());
        }
        let result = (|| {
            let parent = self
                .path
                .parent()
                .ok_or("The settings location is unavailable.")?;
            std::fs::create_dir_all(parent)
                .map_err(|_| "Could not create the settings directory.")?;
            let keys = KeychainStore::new("com.jargon.desktop.vault").map_err(|e| e.to_string())?;
            const VAULT_ID: &str = "9f00af83-4419-461e-8e62-ce09d1cdbf49";
            let mut vault = if self.path.exists() {
                Vault::open(&self.path, VAULT_ID, &keys)
            } else {
                if keys.load(VAULT_ID).map_err(|e| e.to_string())?.is_some() {
                    return Err("Your settings vault is missing, but its encryption key still exists. Restore your encrypted backup; Jargon has preserved the key.".into());
                }
                Vault::create_new(&self.path, VAULT_ID, &keys)
            }
            .map_err(|e| e.to_string())?;
            let mut preferences = vault.preferences().map_err(|e| e.to_string())?;
            let plain = migrate_plain_dictation(&mut preferences);
            if migrate_shortcut_defaults(&mut preferences) | plain {
                // Best effort: if persisting fails the in-memory profile still
                // carries working shortcuts and the next launch retries.
                let _ = vault.save_preferences(&preferences);
            }
            Ok::<_, String>((vault, preferences))
        })();
        let mut inner = self.inner.lock().map_err(|_| "Settings unavailable.")?;
        match result {
            Ok((vault, preferences)) => {
                inner.vault = Some(vault);
                inner.preferences = preferences;
                inner.error = None;
                inner.revision += 1;
                Ok(())
            }
            Err(error) => {
                inner.error = Some(error.clone());
                Err(error)
            }
        }
    }
    pub fn snapshot(&self) -> Result<SettingsSnapshot, String> {
        let i = self.inner.lock().map_err(|_| "Settings unavailable.")?;
        Ok(SettingsSnapshot {
            preferences: i.preferences.clone(),
            revision: i.revision,
            persistent: i.vault.is_some(),
            error: i.error.clone(),
        })
    }
    pub fn save(
        &self,
        expected_revision: u64,
        mut preferences: Preferences,
    ) -> Result<SettingsSnapshot, String> {
        migrate_plain_dictation(&mut preferences);
        preferences.validate().map_err(|e| e.to_string())?;
        let mut i = self.inner.lock().map_err(|_| "Settings unavailable.")?;
        if i.update_maintenance {
            return Err("Encrypted settings are paused for update recovery.".into());
        }
        if expected_revision != i.revision {
            return Err("Settings changed in another window. Refresh and try again.".into());
        }
        i.vault
            .as_mut()
            .ok_or("Unlock your Keychain and reopen encrypted settings before saving.")?
            .save_preferences(&preferences)
            .map_err(|e| e.to_string())?;
        i.preferences = preferences;
        i.revision += 1;
        i.error = None;
        Ok(SettingsSnapshot {
            preferences: i.preferences.clone(),
            revision: i.revision,
            persistent: true,
            error: None,
        })
    }
    pub(crate) fn save_configured(
        &self,
        app: &tauri::AppHandle,
        expected_revision: u64,
        mut preferences: Preferences,
    ) -> Result<SettingsSnapshot, String> {
        migrate_plain_dictation(&mut preferences);
        let previous = self.snapshot()?;
        if previous.revision != expected_revision {
            return Err("Settings changed. Refresh and try again.".into());
        }
        preferences.validate().map_err(|e| e.to_string())?;
        let shell = app
            .try_state::<crate::shell::Shell>()
            .ok_or("Menu controls are still starting.")?;
        let runtime = app.state::<crate::runtime::Runtime>();
        let saved = save_with_controls(
            &previous.preferences,
            &preferences,
            |prefs| shell.configure(prefs).map(|_| ()),
            || {
                let generation = runtime.snapshot()?.generation;
                runtime.commit_maintenance(generation, || {
            if self.snapshot()?.revision != expected_revision {
                return Err("Settings changed. Refresh and try again.".into());
            }
            let status = app.state::<crate::history::HistoryState>().maintain(
                crate::runtime::history::policy_from_preferences(&preferences)?,
            )?;
            let _ = app.emit_to("main", "history-status-v1", status);
            self.save(expected_revision, preferences.clone()).map_err(|error| format!("{error} History retention was already applied; removed entries cannot be restored by retrying this settings change."))
        })
            },
        );
        match saved {
            Ok(snapshot) => {
                runtime.clear_context_sources(app);
                runtime.invalidate_composition(app);
                Ok(snapshot)
            }
            Err(error) => Err(error),
        }
    }
    fn backup(&self, path: &std::path::Path) -> Result<SettingsSnapshot, String> {
        let i = self.inner.lock().map_err(|_| "Settings unavailable.")?;
        i.vault
            .as_ref()
            .ok_or("Open the encrypted vault before backing it up.")?
            .backup(path)
            .map_err(|e| e.to_string())?;
        drop(i);
        self.snapshot()
    }
    fn restore(
        &self,
        path: &std::path::Path,
    ) -> Result<(SettingsSnapshot, Option<PathBuf>), String> {
        let opening = self
            .open_gate
            .try_lock()
            .map_err(|_| "A settings operation is already running.")?;
        {
            let mut i = self.inner.lock().map_err(|_| "Settings unavailable.")?;
            if i.update_maintenance {
                return Err("Encrypted settings are paused for update recovery.".into());
            }
            i.vault = None;
        }
        let keys = KeychainStore::new("com.jargon.desktop.vault").map_err(|e| e.to_string())?;
        let result = Vault::restore(
            path,
            &self.path,
            "9f00af83-4419-461e-8e62-ce09d1cdbf49",
            &keys,
            true,
        )
        .map_err(|e| e.to_string());
        drop(opening);
        let reopened = self.open();
        let preserved = result?;
        reopened?;
        Ok((self.snapshot()?, preserved))
    }
    fn restore_configured(
        &self,
        app: &tauri::AppHandle,
        path: &std::path::Path,
    ) -> Result<SettingsSnapshot, String> {
        let previous = self.snapshot()?;
        let shell = app
            .try_state::<crate::shell::Shell>()
            .ok_or("Menu controls are still starting.")?;
        let (restored, preserved) = self.restore(path)?;
        if let Err(error) = shell.configure(&restored.preferences) {
            if let Some(original) = preserved {
                self.restore(&original).map_err(|failure|format!("Restored controls could not be applied: {error}. Original backup remains at {}. Recovery also failed: {failure}",original.display()))?;
                let _ = shell.configure(&previous.preferences);
                return Err(format!(
                    "Restore was rolled back because the saved controls are unavailable: {error}"
                ));
            }
            return Err(format!("The vault was recovered, but its controls need attention: {error}. Choose a new shortcut in General."));
        }
        app.state::<crate::runtime::Runtime>()
            .maintain_history(app)?;
        Ok(restored)
    }
    /// The caller supplies only native repository operations, never renderer SQL.
    pub(crate) fn with_vault<T>(
        &self,
        operation: impl FnOnce(&mut Vault) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "Encrypted settings unavailable.")?;
        if inner.update_maintenance {
            return Err("Encrypted settings are paused for update recovery.".into());
        }
        let vault = inner
            .vault
            .as_mut()
            .ok_or("Open your encrypted settings before using the library.")?;
        operation(vault)
    }
    pub fn maintain(&self) {
        if let Ok(i) = self.inner.lock() {
            if i.update_maintenance {
                return;
            }
            if let Some(vault) = &i.vault {
                let _ = vault.purge_expired_backups();
            }
        }
    }
}
/// Native updater holds this guard while the History maintenance guard is also held.
/// The paused flag remains until explicit cancel/recovery resumes stores or the app exits.
pub(crate) struct SettingsUpdateGuard<'a> {
    inner: std::sync::MutexGuard<'a, SettingsInner>,
    _opening: std::sync::MutexGuard<'a, ()>,
    path: &'a std::path::Path,
}
impl SettingsState {
    pub(crate) fn begin_update_maintenance(&self) -> Result<SettingsUpdateGuard<'_>, String> {
        let opening = self.open_gate.lock().map_err(|_| "Settings unavailable.")?;
        let mut inner = self.inner.lock().map_err(|_| "Settings unavailable.")?;
        inner.update_maintenance = true;
        Ok(SettingsUpdateGuard {
            inner,
            _opening: opening,
            path: &self.path,
        })
    }
    pub(crate) fn end_update_maintenance(&self) -> Result<(), String> {
        {
            let _opening = self.open_gate.lock().map_err(|_| "Settings unavailable.")?;
            let mut inner = self.inner.lock().map_err(|_| "Settings unavailable.")?;
            inner.update_maintenance = false;
        }
        self.open()
    }
}
impl SettingsUpdateGuard<'_> {
    pub(crate) fn preferences(&self) -> Preferences {
        self.inner.preferences.clone()
    }
    pub(crate) fn close(&mut self) {
        self.inner.vault.take();
    }
    pub(crate) fn checkpoint(
        &mut self,
        destination: &std::path::Path,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<jargon_domain::update_recovery::VaultCheckpoint>, String> {
        let vault = self
            .inner
            .vault
            .as_ref()
            .ok_or("Open encrypted settings before preparing an update.")?;
        vault.backup(destination).map_err(|e| e.to_string())?;
        self.close();
        // SQLCipher uses DELETE/FULL; drop closes its actual handle before hashing.
        Ok(Some(jargon_domain::update_recovery::VaultCheckpoint {
            source_digest: jargon_domain::update_recovery::hash_file(
                self.path,
                jargon_domain::update_recovery::MAX_VAULT_BYTES,
                cancel,
            )
            .map_err(|e| e.to_string())?,
            schema: jargon_vault::SCHEMA_VERSION,
        }))
    }
}
#[tauri::command]
pub async fn settings_ipc(
    app: tauri::AppHandle,
    state: tauri::State<'_, SettingsState>,
    payload: String,
) -> Result<SettingsSnapshot, String> {
    let command: SettingsCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        512 * 1024,
        "Settings request exceeds the limit.",
        "Unsupported settings request.",
    )?;
    if matches!(command, SettingsCommand::Get {}) {
        return state.snapshot();
    }
    let settings = state.inner().clone();
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _reservation = handle
            .state::<crate::runtime::Runtime>()
            .reserve_maintenance()?;
        let refresh_connections = matches!(command, SettingsCommand::Restore {} | SettingsCommand::Reopen {});
        let mut result = match command {
            SettingsCommand::Save {
                expected_revision,
                preferences,
            } => settings.save_configured(&handle, expected_revision, *preferences),
            SettingsCommand::Reopen {} => (|| {
                settings.open()?;
                let snapshot = settings.snapshot()?;
                handle
                    .try_state::<crate::shell::Shell>()
                    .ok_or("Menu controls are still starting.")?
                    .configure(&snapshot.preferences)
                    .map_err(|error| format!("Settings reopened, but controls need attention: {error}. Choose a new shortcut in General."))?;
                handle.state::<crate::runtime::Runtime>().maintain_history(&handle)?;
                Ok(snapshot)
            })(),
            SettingsCommand::Backup {} => {
                if let Some(path) = native_dialog(&handle, 0)? {
                    settings.backup(&path)
                } else {
                    settings.snapshot()
                }
            }
            SettingsCommand::Restore {} => {
                if let Some(path) = native_dialog(&handle, 1)? {
                    settings.restore_configured(&handle, &path)
                } else {
                    settings.snapshot()
                }
            }
            SettingsCommand::Reset {} => {
                if native_dialog(&handle, 2)?.is_some() {
                    let previous = settings.snapshot()?;
                    settings.save_configured(&handle, previous.revision, Preferences::default())
                } else {
                    settings.snapshot()
                }
            }
            SettingsCommand::Get {} => settings.snapshot(),
        };
        if refresh_connections {
            let runtime = handle.state::<crate::runtime::Runtime>();
            // Every connection reloads even when an earlier one fails; the first failure is
            // reported, so the settings never look applied to a connection that kept old ones.
            let reloaded = [
                runtime.refresh_direct_metadata(&settings),
                runtime.refresh_router_metadata(&settings),
                runtime.refresh_anthropic_metadata(&settings),
            ]
            .into_iter()
            .collect::<Result<(), String>>();
            runtime.invalidate_composition(&handle);
            runtime.publish_api_connections(&handle);
            if let (Ok(_), Err(error)) = (&result, reloaded) {
                result = Err(format!(
                    "Settings were applied, but the API connections could not be reloaded: {error}"
                ));
            }
        }
        // Recovery can reopen the preserved original even when the requested
        // restore fails. Publish its new revision so the next save is not stale.
        if let Ok(snapshot) = settings.snapshot() {
            handle
                .state::<crate::runtime::Runtime>()
                .sync_meaning(snapshot.preferences.meaning_model_id.as_deref());
            let _ = handle.emit("settings-changed-v1", snapshot);
        }
        result
    })
    .await
    .map_err(|_| "Settings operation failed.")?
}

// Native selection + confirmation grant file authority; paths never come from JavaScript.
fn native_dialog(app: &tauri::AppHandle, kind: u8) -> Result<Option<PathBuf>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(pick_settings_file(kind));
    })
    .map_err(|_| "Could not open the settings dialog.")?;
    rx.recv()
        .map_err(|_| "The settings dialog closed unexpectedly.".into())
}
/// Runs AppKit panels, so it must be called on the main thread (`native_dialog` puts it there).
#[cfg(target_os = "macos")]
fn pick_settings_file(kind: u8) -> Option<PathBuf> {
    extern "C" {
        fn jargon_confirm_settings_change(restoring: i32) -> i32;
    }
    assert!(
        jargon_domain::native::is_main_thread(),
        "settings panels run on the main thread"
    );
    // SAFETY: integer in, integer out; runs on the main thread, where `native_dialog` puts it.
    let confirm = |restoring| unsafe { jargon_confirm_settings_change(restoring) };
    if kind == 2 {
        return (confirm(0) == 1).then(PathBuf::new);
    }
    let result = jargon_domain::native::pick_vault_file(kind == 0)?;
    if kind == 1 && confirm(1) != 1 {
        return None;
    }
    Some(result)
}
#[cfg(not(target_os = "macos"))]
fn pick_settings_file(_kind: u8) -> Option<PathBuf> {
    None
}
/// Stable identity of a stored accelerator: Carbon's normalized hotkey id for a
/// key chord (so aliases and modifier order compare equal, exactly as the shell
/// compares them), the canonical physical keys for a key-tap shortcut, else the text.
fn shortcut_identity(value: &str) -> String {
    use std::str::FromStr;
    if let Some(combo) = crate::keys::parse(value) {
        return match combo.carbon() {
            Some(shortcut) => format!("key:{}", shortcut.id()),
            None => format!("tap:{}", combo.accelerator()),
        };
    }
    match tauri_plugin_global_shortcut::Shortcut::from_str(value) {
        Ok(shortcut) => format!("key:{}", shortcut.id()),
        Err(_) => format!("raw:{value}"),
    }
}
/// The dictation shortcut is always plain speech-to-text: rewriting belongs to
/// the Prompt shortcut. A profile saved while
/// the dictation shortcut rewrote (`mode: jargon`) is moved to plain dictation,
/// and if it has no Prompt shortcut it adopts the default one when that key is
/// free, so the rewriting it relied on stays one key away. Saves are coerced the
/// same way, so a stale window can never put the dictation key back into
/// rewriting. Returns true when changed.
pub(crate) fn migrate_plain_dictation(prefs: &mut Preferences) -> bool {
    use jargon_vault::{Mode, DEFAULT_PROMPT_SHORTCUT};
    if prefs.mode == Mode::Dictate {
        return false;
    }
    prefs.mode = Mode::Dictate;
    if prefs.prompt_shortcut.is_none() {
        let default = shortcut_identity(DEFAULT_PROMPT_SHORTCUT);
        let taken = [
            Some(&prefs.dictation_shortcut),
            Some(&prefs.cancel_shortcut),
            prefs.plain_shortcut.as_ref(),
            prefs.contextual_shortcut.as_ref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| shortcut_identity(value) == default);
        if !taken {
            prefs.prompt_shortcut = Some(DEFAULT_PROMPT_SHORTCUT.into());
        }
    }
    true
}
/// One-time, additive adoption of the non-colliding default shortcuts for a
/// profile saved before they existed (`shortcut_defaults_version` 0). It only
/// replaces the old Alt+Space default, and only fills Prompt / Command slots
/// that are unset and would not collide with a shortcut the user already has.
/// Afterwards the version is current, so a shortcut the user clears stays cleared and
/// a custom dictation shortcut is never touched. Returns true when changed.
pub(crate) fn migrate_shortcut_defaults(prefs: &mut Preferences) -> bool {
    use jargon_vault::SHORTCUT_DEFAULTS_VERSION;
    if prefs.shortcut_defaults_version >= SHORTCUT_DEFAULTS_VERSION {
        return false;
    }
    if prefs.shortcut_defaults_version < 1 {
        adopt_default_shortcuts(prefs);
    }
    if prefs.shortcut_defaults_version < 2 {
        // Generation 2: every auto-send route is off until the user turns it on.
        // Earlier builds defaulted the local Claude Code and Codex routes to on,
        // so a saved `true` there is the old default, not a choice the user made.
        prefs.auto_send.claude_code = false;
        prefs.auto_send.codex = false;
    }
    prefs.shortcut_defaults_version = SHORTCUT_DEFAULTS_VERSION;
    true
}
fn adopt_default_shortcuts(prefs: &mut Preferences) {
    use jargon_vault::{
        DEFAULT_CONTEXTUAL_SHORTCUT, DEFAULT_DICTATION_SHORTCUT, DEFAULT_PROMPT_SHORTCUT,
        LEGACY_DICTATION_SHORTCUT,
    };
    let others_of = |prefs: &Preferences| -> Vec<String> {
        [
            Some(&prefs.cancel_shortcut),
            prefs.plain_shortcut.as_ref(),
            prefs.prompt_shortcut.as_ref(),
            prefs.contextual_shortcut.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|value| shortcut_identity(value))
        .collect()
    };
    if shortcut_identity(&prefs.dictation_shortcut) == shortcut_identity(LEGACY_DICTATION_SHORTCUT)
        && !others_of(prefs).contains(&shortcut_identity(DEFAULT_DICTATION_SHORTCUT))
    {
        prefs.dictation_shortcut = DEFAULT_DICTATION_SHORTCUT.into();
    }
    let mut taken = others_of(prefs);
    taken.push(shortcut_identity(&prefs.dictation_shortcut));
    for (slot, default) in [
        (&mut prefs.prompt_shortcut, DEFAULT_PROMPT_SHORTCUT),
        (&mut prefs.contextual_shortcut, DEFAULT_CONTEXTUAL_SHORTCUT),
    ] {
        if slot.is_none() && !taken.contains(&shortcut_identity(default)) {
            taken.push(shortcut_identity(default));
            *slot = Some(default.into());
        }
    }
}
/// Settings persistence and OS controls form one reversible transaction. A
/// failed vault/CAS/maintenance operation must restore every old binding.
fn save_with_controls<T>(
    previous: &Preferences,
    next: &Preferences,
    configure: impl Fn(&Preferences) -> Result<(), String>,
    save: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    configure(next)?;
    match save() {
        Ok(value) => Ok(value),
        Err(error) => match configure(previous) {
            Ok(()) => Err(error),
            Err(rollback) => Err(format!("{error} Controls also need attention: {rollback}")),
        },
    }
}
/// Settings over a fresh encrypted vault in a temporary folder, keyed from
/// memory so a test never touches the real Keychain.
#[cfg(test)]
pub(crate) fn fixture() -> (SettingsState, tempfile::TempDir) {
    #[derive(Default)]
    struct Keys(Mutex<Option<jargon_vault::VaultKey>>);
    impl KeyStore for Keys {
        fn load(&self, _: &str) -> jargon_vault::VaultResult<Option<jargon_vault::VaultKey>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn insert(&self, _: &str, key: &jargon_vault::VaultKey) -> jargon_vault::VaultResult<()> {
            *self.0.lock().unwrap() = Some(key.clone());
            Ok(())
        }
    }
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("personal.db");
    let vault = Vault::create_new(
        &path,
        "9f00af83-4419-461e-8e62-ce09d1cdbf49",
        &Keys::default(),
    )
    .unwrap();
    let settings = SettingsState::new(path);
    settings.inner.lock().unwrap().vault = Some(vault);
    (settings, directory)
}
#[cfg(test)]
mod update_tests {
    use super::*;
    #[derive(Default)]
    struct Keys(Mutex<Option<jargon_vault::VaultKey>>);
    impl KeyStore for Keys {
        fn load(&self, _: &str) -> jargon_vault::VaultResult<Option<jargon_vault::VaultKey>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn insert(&self, _: &str, key: &jargon_vault::VaultKey) -> jargon_vault::VaultResult<()> {
            *self.0.lock().unwrap() = Some(key.clone());
            Ok(())
        }
    }
    #[test]
    fn updater_gate_closes_personal_and_blocks_reopen_restore_and_writes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("personal.db");
        let keys = Keys::default();
        let profile = "9f00af83-4419-461e-8e62-ce09d1cdbf49";
        let vault = Vault::create_new(&path, profile, &keys).unwrap();
        let settings = SettingsState::new(path.clone());
        settings.inner.lock().unwrap().vault = Some(vault);
        let checkpoint = directory.path().join("checkpoint.db");
        let mut guard = settings.begin_update_maintenance().unwrap();
        let proof = guard
            .checkpoint(&checkpoint, &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .unwrap();
        drop(guard);
        assert_eq!(proof.schema, jargon_vault::SCHEMA_VERSION);
        assert!(settings.open().is_err());
        assert!(settings.with_vault(|_| Ok(())).is_err());
        assert!(settings.save(0, Preferences::default()).is_err());
        assert!(settings.restore(&checkpoint).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap().len(),
            std::fs::read(&checkpoint).unwrap().len()
        );
        // Reopen with the synthetic key only; the real Keychain is never invoked.
        {
            let mut inner = settings.inner.lock().unwrap();
            inner.update_maintenance = false;
            inner.vault = Some(Vault::open(&path, profile, &keys).unwrap());
        }
        assert!(settings.with_vault(|_| Ok(())).is_ok());
    }
    #[test]
    fn failed_vault_save_restores_all_controls_and_saved_preferences() {
        let settings = SettingsState::new(std::path::PathBuf::from("unused-fixture.db"));
        let previous = settings.snapshot().unwrap().preferences;
        let next = Preferences {
            plain_shortcut: Some("Alt+P".into()),
            prompt_shortcut: Some("Alt+J".into()),
            ..previous.clone()
        };
        let controls = std::cell::RefCell::new(previous.clone());
        let result = save_with_controls(
            &previous,
            &next,
            |p| {
                *controls.borrow_mut() = p.clone();
                Ok(())
            },
            || settings.save(0, next.clone()),
        );
        assert!(result.err().unwrap().contains("encrypted settings"));
        assert_eq!(*controls.borrow(), previous);
        assert_eq!(settings.snapshot().unwrap().preferences, previous);
    }
    #[test]
    fn failed_control_registration_never_saves_and_rollback_failure_is_reported() {
        let previous = Preferences::default();
        let next = Preferences {
            prompt_shortcut: Some("Alt+J".into()),
            ..previous.clone()
        };
        assert!(save_with_controls(
            &previous,
            &next,
            |_| Err("registration".into()),
            || -> Result<(), String> { panic!("must not persist") }
        )
        .is_err());
        let result = save_with_controls(
            &previous,
            &next,
            |p| {
                if p == &previous {
                    Err("rollback refused".into())
                } else {
                    Ok(())
                }
            },
            || -> Result<(), String> { Err("vault save refused".into()) },
        );
        let message = result.unwrap_err();
        assert!(message.contains("vault save refused") && message.contains("rollback refused"));
    }
}

#[cfg(test)]
mod shortcut_migration_tests {
    use super::*;
    use jargon_vault::SHORTCUT_DEFAULTS_VERSION;
    /// A profile exactly as recent builds saved it: explicit nulls, version absent.
    fn saved(dictation: &str, prompt: Option<&str>, contextual: Option<&str>) -> Preferences {
        let mut value = serde_json::to_value(Preferences::default()).unwrap();
        let object = value.as_object_mut().unwrap();
        object.remove("shortcut_defaults_version");
        object.insert("dictation_shortcut".into(), dictation.into());
        object.insert("prompt_shortcut".into(), prompt.into());
        object.insert("contextual_shortcut".into(), contextual.into());
        object.insert("plain_shortcut".into(), serde_json::Value::Null);
        serde_json::from_value(value).unwrap()
    }
    #[test]
    fn old_alt_space_profile_with_nulls_adopts_all_three_defaults_once() {
        let mut prefs = saved("Alt+Space", None, None);
        assert_eq!(prefs.shortcut_defaults_version, 0);
        assert!(migrate_shortcut_defaults(&mut prefs));
        assert_eq!(prefs.dictation_shortcut, "Control+Shift+Space");
        assert_eq!(prefs.prompt_shortcut.as_deref(), Some("Control+Shift+P"));
        assert_eq!(
            prefs.contextual_shortcut.as_deref(),
            Some("Control+Shift+C")
        );
        assert!(prefs.plain_shortcut.is_none());
        assert_eq!(prefs.shortcut_defaults_version, SHORTCUT_DEFAULTS_VERSION);
        assert!(prefs.validate().is_ok());
        assert!(!migrate_shortcut_defaults(&mut prefs));
    }
    #[test]
    fn rewriting_dictation_profile_becomes_plain_and_keeps_a_prompt_key() {
        let mut prefs = Preferences {
            mode: jargon_vault::Mode::Jargon,
            prompt_shortcut: None,
            ..Preferences::default()
        };
        assert!(migrate_plain_dictation(&mut prefs));
        assert_eq!(prefs.mode, jargon_vault::Mode::Dictate);
        assert_eq!(prefs.prompt_shortcut.as_deref(), Some("Control+Shift+P"));
        assert!(!migrate_plain_dictation(&mut prefs));
        // A user's own Prompt key is kept, and a taken default is not forced.
        let mut custom = Preferences {
            mode: jargon_vault::Mode::Jargon,
            prompt_shortcut: Some("Alt+J".into()),
            ..Preferences::default()
        };
        assert!(migrate_plain_dictation(&mut custom));
        assert_eq!(custom.prompt_shortcut.as_deref(), Some("Alt+J"));
        let mut taken = Preferences {
            mode: jargon_vault::Mode::Jargon,
            prompt_shortcut: None,
            contextual_shortcut: Some("Shift+Control+P".into()),
            ..Preferences::default()
        };
        assert!(migrate_plain_dictation(&mut taken));
        assert!(taken.prompt_shortcut.is_none());
        assert!(taken.validate().is_ok());
    }
    #[test]
    fn custom_dictation_shortcut_is_preserved() {
        let mut prefs = saved("Control+Super+S", None, None);
        assert!(migrate_shortcut_defaults(&mut prefs));
        assert_eq!(prefs.dictation_shortcut, "Control+Super+S");
        assert_eq!(prefs.prompt_shortcut.as_deref(), Some("Control+Shift+P"));
    }
    #[test]
    fn existing_prompt_and_command_shortcuts_are_never_replaced() {
        let mut prefs = saved("Alt+Space", Some("Alt+J"), Some("Alt+C"));
        assert!(migrate_shortcut_defaults(&mut prefs));
        assert_eq!(prefs.prompt_shortcut.as_deref(), Some("Alt+J"));
        assert_eq!(prefs.contextual_shortcut.as_deref(), Some("Alt+C"));
    }
    #[test]
    fn colliding_defaults_are_skipped_using_normalized_identity() {
        // Option alias and reordered modifiers still collide with the default.
        let mut prefs = saved("Shift+Control+P", None, Some("Ctrl+Shift+Space"));
        assert!(migrate_shortcut_defaults(&mut prefs));
        assert!(prefs.prompt_shortcut.is_none());
        assert_eq!(
            prefs.contextual_shortcut.as_deref(),
            Some("Ctrl+Shift+Space")
        );
        assert_eq!(prefs.dictation_shortcut, "Shift+Control+P");
        // Legacy Alt+Space stays when the new dictation default is already taken.
        let mut prefs = saved("Option+Space", Some("Control+Shift+Space"), None);
        migrate_shortcut_defaults(&mut prefs);
        assert_eq!(prefs.dictation_shortcut, "Option+Space");
        assert_eq!(
            prefs.contextual_shortcut.as_deref(),
            Some("Control+Shift+C")
        );
        assert_eq!(prefs.shortcut_defaults_version, SHORTCUT_DEFAULTS_VERSION);
    }
    #[test]
    fn a_shortcut_cleared_after_migration_stays_cleared() {
        let mut prefs = saved("Alt+Space", None, None);
        migrate_shortcut_defaults(&mut prefs);
        prefs.prompt_shortcut = None;
        assert!(!migrate_shortcut_defaults(&mut prefs));
        assert!(prefs.prompt_shortcut.is_none());
    }
    #[test]
    fn profiles_saved_before_cli_auto_send_went_opt_in_have_it_reset_once() {
        // Generation 1 (shortcuts adopted, CLI routes still defaulted on).
        let mut prefs = Preferences {
            shortcut_defaults_version: 1,
            prompt_shortcut: None,
            ..Preferences::default()
        };
        prefs.auto_send.claude_code = true;
        prefs.auto_send.codex = true;
        prefs.auto_send.openai = true;
        assert!(migrate_shortcut_defaults(&mut prefs));
        assert!(!prefs.auto_send.claude_code && !prefs.auto_send.codex);
        // Other routes and cleared shortcuts are never touched.
        assert!(prefs.auto_send.openai);
        assert!(prefs.prompt_shortcut.is_none());
        assert_eq!(prefs.shortcut_defaults_version, SHORTCUT_DEFAULTS_VERSION);
        // A route the user turns on afterwards stays on.
        prefs.auto_send.codex = true;
        assert!(!migrate_shortcut_defaults(&mut prefs));
        assert!(prefs.auto_send.codex);
        // Older profiles get the shortcut adoption and the reset together.
        let mut old = saved("Alt+Space", None, None);
        old.auto_send.claude_code = true;
        assert!(migrate_shortcut_defaults(&mut old));
        assert!(!old.auto_send.claude_code);
        assert_eq!(old.dictation_shortcut, "Control+Shift+Space");
    }
    #[test]
    fn new_installs_are_already_current_and_unchanged() {
        let mut prefs = Preferences::default();
        let before = prefs.clone();
        assert!(!migrate_shortcut_defaults(&mut prefs));
        assert_eq!(prefs, before);
    }
    #[test]
    fn modifier_chord_dictation_does_not_block_defaults() {
        let mut prefs = saved("Alt+Super", None, None);
        migrate_shortcut_defaults(&mut prefs);
        assert_eq!(prefs.dictation_shortcut, "Alt+Super");
        assert_eq!(prefs.prompt_shortcut.as_deref(), Some("Control+Shift+P"));
    }
    #[test]
    fn migrated_defaults_pass_the_shell_parser() {
        let prefs = Preferences::default();
        for value in [
            &prefs.dictation_shortcut,
            prefs.prompt_shortcut.as_ref().unwrap(),
            prefs.contextual_shortcut.as_ref().unwrap(),
        ] {
            assert!(crate::keys::parse(value).unwrap().carbon().is_some());
            assert!(
                <tauri_plugin_global_shortcut::Shortcut as std::str::FromStr>::from_str(value)
                    .is_ok()
            );
        }
    }
}
