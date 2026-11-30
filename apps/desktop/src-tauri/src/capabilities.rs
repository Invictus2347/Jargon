//! Native registry orchestration. Picker/discovery run outside authority and vault locks.
use jargon_capabilities::*;
use std::{
    io::Read,
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{Emitter, Manager};
struct Active {
    destination: DestinationRecord,
    refreshed: Instant,
    checked: f64,
    stamp: Option<String>,
    personal_stamp: Option<String>,
}
struct Pending {
    token: String,
    epoch: u32,
    expires: Instant,
    destination: DestinationRecord,
    additions: Vec<CapabilityDescriptorV1>,
}
struct Inner {
    notice: Option<String>,
    suspended: bool,
    active: Option<Active>,
    pending: Option<Pending>,
}
pub struct CapabilityState {
    epoch: AtomicU32,
    inner: Mutex<Inner>,
}
impl Default for CapabilityState {
    fn default() -> Self {
        Self {
            epoch: AtomicU32::new(1),
            inner: Mutex::new(Inner {
                notice: None,
                suspended: true,
                active: None,
                pending: None,
            }),
        }
    }
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}
impl CapabilityState {
    pub fn purge(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            self.epoch.fetch_add(1, Ordering::AcqRel);
            inner.suspended = true;
            inner.notice = None;
            inner.active = None;
            inner.pending = None;
        }
    }
    /// Reserve the command before it can queue behind blocking filesystem work.
    /// A queued worker never gains authority from a later reopened registry.
    fn admit(&self, command: &RegistryCommand) -> std::result::Result<u32, String> {
        let mut inner = self.inner.lock().map_err(|_| "Registry unavailable.")?;
        if matches!(
            command,
            RegistryCommand::Get {} | RegistryCommand::Apply { .. }
        ) {
            if inner.suspended && matches!(command, RegistryCommand::Apply { .. }) {
                return Err(RegistryError::Cancelled.to_string());
            }
            return Ok(self.epoch.load(Ordering::Acquire));
        }
        if inner.suspended
            && !matches!(
                command,
                RegistryCommand::Open {} | RegistryCommand::Close {} | RegistryCommand::Cancel {}
            )
        {
            return Err("Open the registry to continue.".into());
        }
        if matches!(
            command,
            RegistryCommand::Open {} | RegistryCommand::Close {}
        ) {
            inner.suspended = matches!(command, RegistryCommand::Close {});
            inner.active = None;
        }
        inner.pending = None;
        inner.notice = None;
        Ok(self.epoch.fetch_add(1, Ordering::AcqRel) + 1)
    }
    pub(crate) fn preparation_epoch(&self) -> u32 {
        self.epoch.load(Ordering::Acquire)
    }
    pub(crate) fn preparation_snapshot(
        &self,
        settings: &crate::settings::SettingsState,
        expected_epoch: u32,
    ) -> std::result::Result<RegistryView, String> {
        self.view(settings, Some(expected_epoch))
    }
    /// Run only in a worker outside session authority. Polling snapshots stay cheap.
    pub(crate) fn verify_personal_sources(
        &self,
        expected_epoch: u32,
        current: &dyn Fn() -> bool,
    ) -> std::result::Result<(), String> {
        self.verify_personal_with(expected_epoch, current, scan_personal)
    }
    fn verify_personal_with(
        &self,
        expected_epoch: u32,
        current: &dyn Fn() -> bool,
        scan: impl FnOnce(
            &CapabilityScope,
            &dyn Fn() -> bool,
        ) -> std::result::Result<PersonalScan, String>,
    ) -> std::result::Result<(), String> {
        let check = {
            let inner = self.inner.lock().map_err(|_| "Registry unavailable.")?;
            if !current() || !self.current(expected_epoch) || inner.suspended {
                return Err(RegistryError::Cancelled.to_string());
            }
            inner
                .active
                .as_ref()
                .filter(|a| a.destination.personal_discovery_enabled)
                .map(|a| (a.destination.scope.clone(), a.personal_stamp.clone()))
        };
        if let Some((scope, expected)) = check {
            let scan = scan(&scope, &|| current() && self.current(expected_epoch))?;
            if expected.as_ref() != Some(&scan.stamp) {
                return Err(
                    "Personal skill metadata changed or disappeared. Refresh and review again."
                        .into(),
                );
            }
        }
        if !current() || !self.current(expected_epoch) {
            return Err(RegistryError::Cancelled.to_string());
        }
        Ok(())
    }
    fn current(&self, epoch: u32) -> bool {
        self.epoch.load(Ordering::Acquire) == epoch
    }
    fn view(
        &self,
        settings: &crate::settings::SettingsState,
        expected: Option<u32>,
    ) -> std::result::Result<RegistryView, String> {
        let mut inner = self.inner.lock().map_err(|_| "Registry unavailable.")?;
        let epoch = self.epoch.load(Ordering::Acquire);
        if expected.is_some_and(|e| e != epoch) {
            return Err(RegistryError::Cancelled.to_string());
        }
        if inner.suspended {
            return Ok(RegistryView {
                notice: None,
                epoch,
                suspended: true,
                destinations: vec![],
                active: None,
                rows: vec![],
                fresh_for_seconds: 0,
                preview: None,
            });
        }
        if inner
            .pending
            .as_ref()
            .is_some_and(|p| Instant::now() >= p.expires)
        {
            inner.pending = None;
        }
        let destinations = settings
            .with_vault(|v| RegistryRepository::destinations(v).map_err(|e| e.to_string()))?;
        let mut rows = vec![];
        let mut remaining = 0;
        let mut active = None;
        if let Some(a) = &inner.active {
            let d = destinations
                .iter()
                .find(|d| d.scope == a.destination.scope && d.revision == a.destination.revision)
                .ok_or("Destination changed. Activate it again.")?;
            remaining = Duration::from_secs(u64::from(FRESH_SECONDS))
                .saturating_sub(a.refreshed.elapsed())
                .as_secs() as u32;
            active = Some(d.scope.clone());
            let descriptors = settings
                .with_vault(|v| RegistryRepository::rows(v, &d.scope).map_err(|e| e.to_string()))?;
            rows = descriptors
                .into_iter()
                .map(|descriptor| {
                    let mut availability =
                        availability(&descriptor, remaining > 0, Some(a.checked));
                    if !d.discovery_enabled
                        && descriptor.provenance.method == SourceMethod::ProjectSkillMetadata
                    {
                        availability.discovered.state = CapabilityFact::Disabled;
                    }
                    if !d.personal_discovery_enabled
                        && descriptor.provenance.method == SourceMethod::PersonalSkillMetadata
                    {
                        availability.discovered.state = CapabilityFact::Disabled;
                    }
                    CapabilityRow {
                        descriptor,
                        availability,
                    }
                })
                .collect();
        }
        let preview = inner.pending.as_ref().map(|p| CatalogPreview {
            token: p.token.clone(),
            scope: p.destination.scope.clone(),
            additions: p.additions.clone(),
            expires_in_seconds: p
                .expires
                .saturating_duration_since(Instant::now())
                .as_secs()
                .min(300) as u32,
        });
        Ok(RegistryView {
            notice: inner.notice.clone(),
            epoch,
            suspended: false,
            destinations: destinations.into_iter().map(|d| d.view()).collect(),
            active,
            rows,
            fresh_for_seconds: remaining,
            preview,
        })
    }
}
fn pick(app: &tauri::AppHandle, project: bool) -> std::result::Result<Option<PathBuf>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        let path = jargon_domain::native::pick_capability_source(project);
        #[cfg(not(target_os = "macos"))]
        let path = None;
        let _ = tx.send(path);
    })
    .map_err(|_| "Could not open the registry picker.")?;
    rx.recv()
        .map_err(|_| "The registry picker closed unexpectedly.".into())
}
// All writes take authority -> registry -> vault, matching lifecycle invalidation.
// Never acquire Runtime authority while holding the registry mutex.
fn commit<T>(
    app: &tauri::AppHandle,
    epoch: u32,
    operation: impl FnOnce(&mut jargon_vault::Vault, &mut Inner) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let runtime = app.state::<crate::runtime::Runtime>();
    let reservation = runtime.reserve_maintenance()?;
    let state = app.state::<CapabilityState>();
    let settings = app.state::<crate::settings::SettingsState>();
    runtime.commit_maintenance(reservation.generation(), || {
        let mut inner = state.inner.lock().map_err(|_| "Registry unavailable.")?;
        if !state.current(epoch) || inner.suspended {
            return Err(RegistryError::Cancelled.to_string());
        }
        settings.with_vault(|vault| operation(vault, &mut inner))
    })
}
fn scan_personal(
    scope: &CapabilityScope,
    current: &dyn Fn() -> bool,
) -> std::result::Result<PersonalScan, String> {
    let home = std::env::var_os("HOME").ok_or("Personal home directory is unavailable.")?;
    discover_personal(std::path::Path::new(&home), scope, current).map_err(|e| e.to_string())
}
fn refresh(app: &tauri::AppHandle, id: &str, epoch: u32) -> std::result::Result<(), String> {
    let state = app.state::<CapabilityState>();
    let settings = app.state::<crate::settings::SettingsState>();
    let destination = settings
        .with_vault(|v| RegistryRepository::destination(v, id).map_err(|e| e.to_string()))?;
    commit(app, epoch, |_, inner| {
        inner.active = None;
        Ok(())
    })?;
    let scanned = if destination.discovery_enabled {
        Some(discover_project(&destination, &|| state.current(epoch)).map_err(|e| e.to_string())?)
    } else {
        None
    };
    let personal = if destination.personal_discovery_enabled {
        Some(scan_personal(&destination.scope, &|| state.current(epoch))?)
    } else {
        None
    };
    commit(app, epoch, |vault, inner| {
        let latest = RegistryRepository::destination(vault, id).map_err(|e| e.to_string())?;
        if latest.scope != destination.scope || latest.revision != destination.revision {
            return Err(RegistryError::Conflict.to_string());
        }
        let stamp = if let Some((rows, stamp)) = scanned {
            RegistryRepository::sync_discovery(vault, &destination, rows)
                .map_err(|e| e.to_string())?;
            Some(stamp)
        } else {
            None
        };
        let personal_stamp = if let Some(scan) = personal {
            RegistryRepository::sync_personal(vault, &destination, scan.rows)
                .map_err(|e| e.to_string())?;
            inner.notice = Some(format!("Personal metadata: {} entries skipped (unsupported, malformed, oversized or linked). Only names and descriptions are eligible; no bodies, assets or scripts were read.", scan.skipped));
            Some(scan.stamp)
        } else {
            None
        };
        inner.active = Some(Active {
            destination,
            refreshed: Instant::now(),
            checked: now(),
            stamp,
            personal_stamp,
        });
        Ok(())
    })
}
fn watch(app: &tauri::AppHandle, expected: u32) {
    let state = app.state::<CapabilityState>();
    let next = {
        let Ok(inner) = state.inner.lock() else {
            return;
        };
        if !state.current(expected) || inner.suspended || inner.pending.is_some() {
            return;
        }
        inner
            .active
            .as_ref()
            .filter(|a| a.destination.discovery_enabled)
            .map(|a| {
                (
                    a.destination.clone(),
                    a.stamp.clone(),
                    a.refreshed.elapsed(),
                    state.epoch.load(Ordering::Acquire),
                )
            })
    };
    let Some((destination, previous, elapsed, epoch)) = next else {
        return;
    };
    let stamp = metadata_stamp(std::path::Path::new(&destination.project_root), &|| {
        state.current(epoch)
    });
    if elapsed < Duration::from_secs(300) && stamp.as_ref().ok() == previous.as_ref() {
        return;
    }
    // Revoke admitted Run immediately; a maintenance worker may still be active.
    let runtime = app.state::<crate::runtime::Runtime>();
    if runtime
        .snapshot()
        .and_then(|s| runtime.commit_registry_change(s.generation, || Ok(())))
        .is_err()
    {
        return;
    }
    // Invalidity is published even if the source disappears or a scan cannot complete.
    if commit(app, epoch, |_, inner| {
        if let Some(active) = &mut inner.active {
            active.refreshed = Instant::now() - Duration::from_secs(301);
        }
        Ok(())
    })
    .is_err()
    {
        return;
    }
    let result = if stamp.is_ok() {
        refresh(app, &destination.scope.destination_id, epoch)
    } else {
        Err(RegistryError::Unavailable.to_string())
    };
    let _ = app.emit("capability-registry-changed-v1", ());
    if let Err(error) = result {
        // Only a registry that has since moved on (a newer epoch, privacy suspension or busy
        // maintenance) refuses this notice; its own view replaces the stale destination.
        let _ = commit(app, epoch, |_, inner| {
            inner.active = None;
            inner.notice = Some(error);
            Ok(())
        });
    }
}
#[tauri::command]
pub async fn capability_registry_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> std::result::Result<RegistryView, String> {
    let command: RegistryCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        64 * 1024,
        RegistryError::TooLarge.to_string(),
        "Unsupported registry command.".into(),
    )?;
    let runtime = app.state::<crate::runtime::Runtime>();
    let generation = runtime.snapshot()?.generation;
    let admit = || app.state::<CapabilityState>().admit(&command);
    let epoch = if matches!(command, RegistryCommand::Get {}) {
        runtime.commit_maintenance(generation, admit)
    } else {
        runtime.commit_registry_change(generation, admit)
    }?;
    tauri::async_runtime::spawn_blocking(move || execute(&app, command, epoch))
        .await
        .map_err(|_| "Registry worker stopped.".to_string())?
}
fn execute(
    app: &tauri::AppHandle,
    command: RegistryCommand,
    epoch: u32,
) -> std::result::Result<RegistryView, String> {
    let state = app.state::<CapabilityState>();
    let settings = app.state::<crate::settings::SettingsState>();
    if !state.current(epoch) {
        return Err(RegistryError::Cancelled.to_string());
    }
    match command {
        RegistryCommand::Get {} => watch(app, epoch),
        RegistryCommand::Open {} | RegistryCommand::Close {} | RegistryCommand::Cancel {} => {}
        RegistryCommand::Activate { destination_id }
        | RegistryCommand::Refresh { destination_id } => refresh(app, &destination_id, epoch)?,
        RegistryCommand::AddDestination { setup } => add_destination(app, epoch, setup)?,
        RegistryCommand::SetDiscovery {
            destination_id,
            expected_revision,
            enabled,
        } => {
            change_rows(app, epoch, |vault| {
                RegistryRepository::set_discovery(
                    vault,
                    &destination_id,
                    expected_revision,
                    enabled,
                )
                .map_err(|e| e.to_string())
            })?;
            refresh(app, &destination_id, epoch)?;
        }
        RegistryCommand::SetPersonalDiscovery {
            destination_id,
            expected_revision,
            enabled,
        } => {
            change_rows(app, epoch, |vault| {
                RegistryRepository::set_personal_discovery(
                    vault,
                    &destination_id,
                    expected_revision,
                    enabled,
                )
                .map_err(|e| e.to_string())
            })?;
            refresh(app, &destination_id, epoch)?;
        }
        RegistryCommand::RemoveDestination {
            destination_id,
            expected_revision,
        } => change_rows(app, epoch, |vault| {
            RegistryRepository::remove_destination(vault, &destination_id, expected_revision)
                .map_err(|e| e.to_string())
        })?,
        RegistryCommand::RemoveCapability {
            destination_id,
            capability_id,
            expected_revision,
        } => {
            change_rows(app, epoch, |vault| {
                RegistryRepository::remove_row(
                    vault,
                    &destination_id,
                    &capability_id,
                    expected_revision,
                )
                .map_err(|e| e.to_string())
            })?;
            refresh(app, &destination_id, epoch)?;
        }
        RegistryCommand::PreviewManual {
            destination_id,
            capability,
        } => {
            let destination = settings.with_vault(|v| {
                RegistryRepository::destination(v, &destination_id).map_err(|e| e.to_string())
            })?;
            let row =
                manual_descriptor(&destination.scope, capability).map_err(|e| e.to_string())?;
            publish_pending(&state, epoch, destination, vec![row])?;
        }
        RegistryCommand::PreviewManifest { destination_id } => {
            preview_manifest(app, epoch, &destination_id)?
        }
        RegistryCommand::Apply { token } => apply_pending(app, epoch, &token)?,
    }
    state.view(&settings, Some(epoch))
}
/// A registry row change; the active destination is re-read afterwards.
fn change_rows<T>(
    app: &tauri::AppHandle,
    epoch: u32,
    change: impl FnOnce(&mut jargon_vault::Vault) -> std::result::Result<T, String>,
) -> std::result::Result<(), String> {
    commit(app, epoch, |vault, inner| {
        change(vault)?;
        inner.active = None;
        Ok(())
    })
}
fn add_destination(
    app: &tauri::AppHandle,
    epoch: u32,
    setup: DestinationSetup,
) -> std::result::Result<(), String> {
    let Some(path) = pick(app, true)? else {
        return Ok(());
    };
    let project = picked_project(&path).map_err(|e| e.to_string())?;
    commit(app, epoch, |vault, _| {
        RegistryRepository::add(vault, setup, &project)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}
/// Reads a manifest the user picked, refusing links and a file that changes while read.
fn preview_manifest(
    app: &tauri::AppHandle,
    epoch: u32,
    destination_id: &str,
) -> std::result::Result<(), String> {
    let destination = app
        .state::<crate::settings::SettingsState>()
        .with_vault(|v| {
            RegistryRepository::destination(v, destination_id).map_err(|e| e.to_string())
        })?;
    let Some(path) = pick(app, false)? else {
        return Ok(());
    };
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "Could not open selected manifest.")?;
    let metadata = file
        .metadata()
        .map_err(|_| "Could not inspect selected manifest.")?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(RegistryError::UnsafeSource.to_string());
    }
    let mut bytes = vec![];
    (&file)
        .take(MAX_IMPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read selected manifest.")?;
    let after = file
        .metadata()
        .map_err(|_| "Could not recheck selected manifest.")?;
    if metadata.len() != after.len()
        || metadata.mtime() != after.mtime()
        || metadata.mtime_nsec() != after.mtime_nsec()
        || metadata.ctime() != after.ctime()
        || metadata.ctime_nsec() != after.ctime_nsec()
    {
        return Err(RegistryError::SourceChanged.to_string());
    }
    let mut rows = decode_manifest(&bytes, &destination.scope).map_err(|e| e.to_string())?;
    let hash = digest(&bytes);
    for row in &mut rows {
        row.provenance.method = SourceMethod::Manifest;
        row.provenance.metadata_sha256 = hash.clone();
        row.provenance.source_version = "reviewed-manifest-v1".into();
    }
    publish_pending(&app.state::<CapabilityState>(), epoch, destination, rows)
}
fn apply_pending(
    app: &tauri::AppHandle,
    epoch: u32,
    token: &str,
) -> std::result::Result<(), String> {
    commit(app, epoch, |vault, inner| {
        let pending = inner
            .pending
            .as_ref()
            .ok_or(RegistryError::Expired.to_string())?;
        if pending.token != token || pending.epoch != epoch || Instant::now() >= pending.expires {
            return Err(RegistryError::Expired.to_string());
        }
        RegistryRepository::import(vault, &pending.destination, pending.additions.clone())
            .map_err(|e| e.to_string())?;
        inner.pending = None;
        Ok(())
    })
}
fn publish_pending(
    state: &CapabilityState,
    epoch: u32,
    destination: DestinationRecord,
    additions: Vec<CapabilityDescriptorV1>,
) -> std::result::Result<(), String> {
    let mut inner = state.inner.lock().map_err(|_| "Registry unavailable.")?;
    if !state.current(epoch) || inner.suspended {
        return Err(RegistryError::Cancelled.to_string());
    }
    inner.pending = Some(Pending {
        token: uuid::Uuid::new_v4().to_string(),
        epoch,
        expires: Instant::now() + Duration::from_secs(300),
        destination,
        additions,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_starts_suspended_and_privacy_invalidates_inflight_epoch() {
        let state = CapabilityState::default();
        assert!(state
            .admit(&RegistryCommand::Refresh {
                destination_id: "fixture".into()
            })
            .is_err());
        let epoch = state.admit(&RegistryCommand::Open {}).unwrap();
        assert!(state.current(epoch));
        state.purge();
        assert!(!state.current(epoch));
        let inner = state.inner.lock().unwrap();
        assert!(inner.suspended && inner.active.is_none() && inner.pending.is_none());
    }
    #[test]
    fn new_operation_supersedes_old_preview_epoch() {
        let state = CapabilityState::default();
        let old = state.admit(&RegistryCommand::Open {}).unwrap();
        let current = state
            .admit(&RegistryCommand::Refresh {
                destination_id: "fixture".into(),
            })
            .unwrap();
        assert!(current > old && !state.current(old));
    }
    #[test]
    fn queued_open_and_mutation_cannot_resume_after_privacy_or_new_open() {
        let state = CapabilityState::default();
        let queued_open = state.admit(&RegistryCommand::Open {}).unwrap();
        let queued_read = state.admit(&RegistryCommand::Get {}).unwrap();
        state.purge();
        assert!(!state.current(queued_open) && !state.current(queued_read));
        let reopened = state.admit(&RegistryCommand::Open {}).unwrap();
        let queued_write = state
            .admit(&RegistryCommand::Refresh {
                destination_id: "fixture".into(),
            })
            .unwrap();
        let queued_close = state.admit(&RegistryCommand::Close {}).unwrap();
        let newer = state.admit(&RegistryCommand::Open {}).unwrap();
        assert!(newer > reopened);
        assert!(!state.current(queued_write) && !state.current(queued_close));
        assert!(!state.inner.lock().unwrap().suspended);
        let queued_cancel = state.admit(&RegistryCommand::Cancel {}).unwrap();
        state.admit(&RegistryCommand::Open {}).unwrap();
        assert!(!state.current(queued_cancel));
    }
}

#[cfg(test)]
mod personal_freshness_tests {
    use super::*;
    fn active() -> CapabilityState {
        let state = CapabilityState::default();
        {
            let mut inner = state.inner.lock().unwrap();
            inner.suspended = false;
            inner.active = Some(Active {
                destination: DestinationRecord {
                    scope: CapabilityScope {
                        destination_id: uuid::Uuid::new_v4().to_string(),
                        project_id: uuid::Uuid::new_v4().to_string(),
                        adapter: DestinationAdapter::CodexProjectSkills,
                        app_version: "fixture".into(),
                        account_scope: "fixture".into(),
                    },
                    label: "fixture".into(),
                    project_label: "fixture".into(),
                    project_root: "/fixture".into(),
                    excluded_sources: vec![],
                    revision: 1,
                    discovery_enabled: false,
                    personal_discovery_enabled: true,
                },
                refreshed: Instant::now(),
                checked: 1.0,
                stamp: None,
                personal_stamp: Some("reviewed".into()),
            });
        }
        state
    }
    #[test]
    fn action_revalidation_rejects_changed_metadata_and_privacy_or_source_change_during_scan() {
        let state = active();
        let epoch = state.preparation_epoch();
        assert!(state
            .verify_personal_with(epoch, &|| true, |_, _| Ok(PersonalScan {
                rows: vec![],
                stamp: "changed".into(),
                skipped: 0
            }))
            .is_err());
        assert!(state
            .verify_personal_with(epoch, &|| true, |_, current| {
                // Source opt-in change can acquire the registry mutex while IO is running.
                state.admit(&RegistryCommand::SetPersonalDiscovery {
                    destination_id: "fixture".into(),
                    expected_revision: 1,
                    enabled: false,
                })?;
                assert!(!current());
                Ok(PersonalScan {
                    rows: vec![],
                    stamp: "reviewed".into(),
                    skipped: 0,
                })
            })
            .is_err());
        let state = active();
        let epoch = state.preparation_epoch();
        assert!(state
            .verify_personal_with(epoch, &|| true, |_, current| {
                state.purge();
                assert!(!current());
                Ok(PersonalScan {
                    rows: vec![],
                    stamp: "reviewed".into(),
                    skipped: 0,
                })
            })
            .is_err());
    }
}
