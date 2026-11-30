//! Content-free operational diagnostics. There is intentionally no free-text event field.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use ts_rs::TS;
const MAX_BYTES: usize = 10 * 1024 * 1024;
const MAX_EVENTS: usize = 4096;
const RETENTION_MS: u64 = 7 * 24 * 60 * 60 * 1000;
macro_rules! choices {
    ($name:ident { $($variant:ident),+ }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $($variant),+
        }
    };
}
choices!(DiagnosticStage {
    Capture,
    Asr,
    Resolver,
    Context,
    ModelLoad,
    LocalGeneration,
    RemoteGeneration,
    Review,
    Insertion,
    Invocation,
    Update,
    Storage
});
choices!(DiagnosticOutcome {
    Succeeded,
    Cancelled,
    PermissionDenied,
    ModelUnavailable,
    MemoryPressure,
    ProviderUnavailable,
    TargetChanged,
    UpdateRejected,
    StorageUnavailable,
    InvalidResponse,
    PolicyDenied,
    Authentication,
    QuotaExhausted,
    RateLimited,
    TimedOut,
    Failed,
    OutcomeUnknown
});
choices!(DiagnosticLengthBucket {
    Empty,
    Short,
    Medium,
    Long
});
choices!(DiagnosticModelVersion {
    None,
    Unknown,
    WhisperBaseEnGgml,
    ParakeetTdt06bV3Int8,
    Gpt41Mini20250414
});
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticVersions {
    pub app: [u16; 3],
    pub runtime_schema: u16,
    pub model: DiagnosticModelVersion,
    pub policy: u32,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticEvent {
    request_id: String,
    at_ms: u64,
    stage: DiagnosticStage,
    outcome: DiagnosticOutcome,
    duration_ms: u32,
    item_count: u16,
    length: DiagnosticLengthBucket,
    versions: DiagnosticVersions,
}
impl DiagnosticEvent {
    pub fn record(
        now: u64,
        stage: DiagnosticStage,
        outcome: DiagnosticOutcome,
        duration_ms: u32,
        item_count: u16,
        length: DiagnosticLengthBucket,
        versions: DiagnosticVersions,
    ) -> Self {
        Self {
            request_id: uuid::Uuid::new_v4().to_string(),
            at_ms: now,
            stage,
            outcome,
            duration_ms: duration_ms.min(3_600_000),
            item_count: item_count.min(4096),
            length,
            versions,
        }
    }
    pub fn request_id(&self) -> &str {
        &self.request_id
    }
    fn valid(&self) -> bool {
        uuid::Uuid::parse_str(&self.request_id)
            .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == self.request_id)
            && self.duration_ms <= 3_600_000
            && self.item_count <= 4096
            && self.versions.runtime_schema > 0
    }
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticManifest {
    pub schema_version: u16,
    pub event_count: u32,
    pub oldest_ms: Option<u64>,
    pub newest_ms: Option<u64>,
    pub retention_days: u8,
    pub contains_content: bool,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticBundle {
    pub manifest: DiagnosticManifest,
    pub events: Vec<DiagnosticEvent>,
}
impl DiagnosticBundle {
    fn new(events: Vec<DiagnosticEvent>) -> Self {
        Self {
            manifest: DiagnosticManifest {
                schema_version: 1,
                event_count: events.len() as u32,
                oldest_ms: events.first().map(|e| e.at_ms),
                newest_ms: events.last().map(|e| e.at_ms),
                retention_days: 7,
                contains_content: false,
            },
            events,
        }
    }
    fn validate(&self) -> Result<(), String> {
        let expected = Self::new(self.events.clone()).manifest;
        if self.manifest.schema_version != 1
            || self.manifest.event_count != expected.event_count
            || self.manifest.oldest_ms != expected.oldest_ms
            || self.manifest.newest_ms != expected.newest_ms
            || self.manifest.retention_days != 7
            || self.manifest.contains_content
            || self.events.len() > MAX_EVENTS
            || !self.events.iter().all(DiagnosticEvent::valid)
            || self.events.windows(2).any(|w| w[0].at_ms > w[1].at_ms)
        {
            return Err("Diagnostics are invalid; recording is disabled.".into());
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("Diagnostics exceed the local limit.".into());
        }
        let bundle: Self = serde_json::from_slice(bytes)
            .map_err(|_| "Diagnostics are invalid; recording is disabled.")?;
        bundle.validate()?;
        Ok(bundle)
    }
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct ExportPreview {
    pub id: String,
    pub exact_json: String,
    pub bytes: u32,
    pub destination: Option<String>,
    pub destination_id: Option<String>,
}
#[derive(Serialize, JsonSchema, TS)]
pub struct DiagnosticsSnapshot {
    pub enabled: bool,
    pub event_count: u32,
    pub storage_error: bool,
    pub preview: Option<ExportPreview>,
    pub recipes: Vec<SupportRecipe>,
}
#[derive(Serialize, JsonSchema, TS)]
pub struct SupportRecipe {
    pub outcome: DiagnosticOutcome,
    pub instruction: String,
}
fn recipes() -> Vec<SupportRecipe> {
    [
        (
            DiagnosticOutcome::PermissionDenied,
            "Review the relevant microphone, accessibility or screen permission in System Settings; retry explicitly.",
        ),
        (
            DiagnosticOutcome::ModelUnavailable,
            "Check the selected model is installed and verified; keep an existing installed model while repairing downloads.",
        ),
        (
            DiagnosticOutcome::MemoryPressure,
            "Close unused work, choose a smaller installed model, and retry explicitly.",
        ),
        (
            DiagnosticOutcome::ProviderUnavailable,
            "Check the selected provider and quota. An uncertain request may incur usage; retry only intentionally.",
        ),
        (
            DiagnosticOutcome::TargetChanged,
            "Return to the intended field and review the result before a new insertion. Do not repeat insertion blindly.",
        ),
        (
            DiagnosticOutcome::UpdateRejected,
            "Keep the installed version. Retry the verified update download or consult signed release instructions.",
        ),
    ]
    .into_iter()
    .map(|(outcome, instruction)| SupportRecipe {
        outcome,
        instruction: instruction.into(),
    })
    .collect()
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredDiagnostics {
    enabled: bool,
    bundle: DiagnosticBundle,
}
struct Pending {
    view: ExportPreview,
    destination: Option<PathBuf>,
    expires_ms: u64,
}
pub struct DiagnosticsStore {
    path: PathBuf,
    events: VecDeque<DiagnosticEvent>,
    enabled: bool,
    fault: bool,
    pending: Option<Pending>,
    generation: Option<u32>,
}
impl DiagnosticsStore {
    pub fn open(path: PathBuf, now: u64) -> Self {
        let mut store = Self {
            path,
            events: VecDeque::new(),
            enabled: true,
            fault: false,
            pending: None,
            generation: None,
        };
        let directory_ready = (|| -> std::io::Result<()> {
            let parent = store
                .path
                .parent()
                .ok_or(std::io::ErrorKind::InvalidInput)?;
            fs::create_dir_all(parent)?;
            if !fs::symlink_metadata(parent)?.is_dir() {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
            }
            Ok(())
        })();
        if directory_ready.is_err() || cleanup_local_temps(&store.path).is_err() {
            store.enabled = false;
            store.fault = true;
            return store;
        }
        if store.path.exists() {
            let loaded = (|| {
                let meta = fs::symlink_metadata(&store.path).map_err(|_| ())?;
                if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
                    return Err(());
                }
                let mut bytes = Vec::new();
                fs::File::open(&store.path)
                    .map_err(|_| ())?
                    .take((MAX_BYTES + 1) as u64)
                    .read_to_end(&mut bytes)
                    .map_err(|_| ())?;
                if bytes.len() > MAX_BYTES {
                    return Err(());
                }
                let stored: StoredDiagnostics = serde_json::from_slice(&bytes).map_err(|_| ())?;
                stored.bundle.validate().map_err(|_| ())?;
                Ok(stored)
            })();
            match loaded {
                Ok(stored) => {
                    store.events = stored.bundle.events.into();
                    store.enabled = stored.enabled;
                }
                Err(()) => {
                    store.enabled = false;
                    store.fault = true;
                }
            }
        }
        let count = store.events.len();
        store.prune(now);
        if count != store.events.len() {
            // A failed write disables recording and sets `fault`, which every snapshot
            // reports as `storage_error`.
            let _ = store.persist();
        }
        store
    }
    fn prune(&mut self, now: u64) {
        self.events
            .retain(|e| e.at_ms <= now && now - e.at_ms < RETENTION_MS);
        while self.events.len() > MAX_EVENTS {
            self.events.pop_front();
        }
    }
    fn bundle(&self) -> DiagnosticBundle {
        DiagnosticBundle::new(self.events.iter().cloned().collect())
    }
    fn persist(&mut self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&StoredDiagnostics {
            enabled: self.enabled,
            bundle: self.bundle(),
        })
        .map_err(|_| "Diagnostics could not be encoded.")?;
        if bytes.len() > MAX_BYTES || atomic_write(&self.path, &bytes).is_err() {
            self.fault = true;
            self.enabled = false;
            self.pending = None;
            return Err("Diagnostics storage is unavailable; recording is disabled.".into());
        }
        Ok(())
    }
    pub fn append(&mut self, event: DiagnosticEvent, now: u64) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if !event.valid() || event.at_ms > now || now - event.at_ms >= RETENTION_MS {
            self.enabled = false;
            self.fault = true;
            self.pending = None;
            return Err("Diagnostics event rejected; recording is disabled.".into());
        }
        self.prune(now);
        if self.events.back().is_some_and(|e| e.at_ms > event.at_ms) {
            return Err("Diagnostics clock moved backward.".into());
        }
        self.events.push_back(event);
        self.prune(now);
        self.persist()
    }
    pub fn bind_generation(&mut self, generation: u32) {
        if self.generation != Some(generation) {
            self.pending = None;
            self.generation = Some(generation);
        }
    }
    pub fn snapshot(&mut self, now: u64) -> DiagnosticsSnapshot {
        if self.pending.as_ref().is_some_and(|p| {
            now >= p.expires_ms
                || DiagnosticBundle::decode(p.view.exact_json.as_bytes()).map_or(true, |b| {
                    b.events
                        .iter()
                        .any(|e| e.at_ms > now || now - e.at_ms >= RETENTION_MS)
                })
        }) {
            self.pending = None;
        }
        let count = self.events.len();
        self.prune(now);
        if count != self.events.len() {
            // A failed write disables recording and sets `fault`, which every snapshot
            // reports as `storage_error`.
            let _ = self.persist();
        }
        DiagnosticsSnapshot {
            enabled: self.enabled,
            event_count: self.events.len() as u32,
            storage_error: self.fault,
            preview: self.pending.as_ref().map(|p| p.view.clone()),
            recipes: recipes(),
        }
    }
    pub fn prepare(&mut self, now: u64) -> Result<(), String> {
        if self.fault {
            return Err("Diagnostics storage must be cleared before export.".into());
        }
        let count = self.events.len();
        self.prune(now);
        if count != self.events.len() {
            self.persist()?;
        }
        let exact_json = serde_json::to_string_pretty(&self.bundle())
            .map_err(|_| "Diagnostics could not be encoded.")?;
        if exact_json.len() > MAX_BYTES {
            return Err("Diagnostics export exceeds the limit.".into());
        }
        let view = ExportPreview {
            id: uuid::Uuid::new_v4().to_string(),
            bytes: exact_json.len() as u32,
            exact_json,
            destination: None,
            destination_id: None,
        };
        self.pending = Some(Pending {
            view,
            destination: None,
            expires_ms: now.saturating_add(300_000),
        });
        Ok(())
    }
    pub fn select_destination(
        &mut self,
        id: &str,
        destination: Option<PathBuf>,
    ) -> Result<(), String> {
        let pending = self
            .pending
            .as_mut()
            .filter(|p| p.view.id == id)
            .ok_or("Diagnostics review expired.")?;
        pending.view.destination = destination.as_ref().map(|p| p.display().to_string());
        pending.view.destination_id = destination
            .as_ref()
            .map(|_| uuid::Uuid::new_v4().to_string());
        pending.destination = destination;
        Ok(())
    }
    pub fn confirm(&mut self, id: &str, destination_id: &str, now: u64) -> Result<(), String> {
        let pending = self
            .pending
            .take()
            .filter(|p| p.view.id == id && p.view.destination_id.as_deref() == Some(destination_id))
            .ok_or("Diagnostics review or destination changed.")?;
        let destination = pending
            .destination
            .ok_or("Choose an export destination first.")?;
        let bundle = DiagnosticBundle::decode(pending.view.exact_json.as_bytes())?;
        if now >= pending.expires_ms
            || bundle
                .events
                .iter()
                .any(|e| e.at_ms > now || now - e.at_ms >= RETENTION_MS)
        {
            return Err("Diagnostics review expired; create a new preview.".into());
        }
        atomic_write(&destination, pending.view.exact_json.as_bytes())
            .map_err(|_| "Diagnostics export could not be written.".into())
    }
    pub fn cancel(&mut self) {
        self.pending = None;
    }
    pub fn clear(&mut self) -> Result<(), String> {
        self.pending = None;
        self.events.clear();
        match fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                self.enabled = false;
                self.fault = true;
                return Err("Diagnostics could not be cleared; recording is disabled.".into());
            }
        }
        self.fault = false;
        self.persist()
    }
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        self.cancel();
        if enabled && self.fault {
            return Err("Clear unavailable diagnostics before enabling recording.".into());
        }
        self.enabled = enabled;
        self.persist()
    }
}
// The configured local store lives in its own native diagnostics directory.
fn cleanup_local_temps(path: &Path) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if let Some(id) = name
            .strip_prefix(".jargon-diagnostics-")
            .and_then(|n| n.strip_suffix(".tmp"))
        {
            if uuid::Uuid::parse_str(id).is_ok_and(|id| id.get_version_num() == 4) {
                fs::remove_file(entry.path())?;
            }
        }
    }
    Ok(())
}
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    atomic_write_checked(path, bytes, || Ok(()))
}
fn atomic_write_checked(
    path: &Path,
    bytes: &[u8],
    before_commit: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.is_file() {
            return Err(std::io::Error::other("invalid destination"));
        }
    }
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("invalid destination"))?;
    let temp = parent.join(format!(".jargon-diagnostics-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        before_commit()?;
        fs::rename(&temp, path)?;
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}
#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum DiagnosticsCommand {
    Get {},
    Prepare {},
    ChooseDestination {
        preview_id: String,
    },
    Confirm {
        preview_id: String,
        destination_id: String,
    },
    Cancel {},
    Clear {},
    SetEnabled {
        enabled: bool,
    },
}
pub fn decode_command(payload: &str) -> Result<DiagnosticsCommand, String> {
    crate::json_payload::decode_bounded(
        payload,
        2048,
        "Diagnostics request exceeds the limit.".into(),
        "Unsupported diagnostics request.".into(),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn event(now: u64) -> DiagnosticEvent {
        DiagnosticEvent::record(
            now,
            DiagnosticStage::RemoteGeneration,
            DiagnosticOutcome::ProviderUnavailable,
            123,
            1,
            DiagnosticLengthBucket::Short,
            DiagnosticVersions {
                app: [0, 1, 0],
                runtime_schema: 1,
                model: DiagnosticModelVersion::Gpt41Mini20250414,
                policy: 1,
            },
        )
    }
    fn store(dir: &tempfile::TempDir) -> DiagnosticsStore {
        DiagnosticsStore::open(dir.path().join("diagnostics.json"), RETENTION_MS)
    }
    #[test]
    fn uncertain_invocation_export_is_content_free_and_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        let mut invocation = event(1);
        invocation.stage = DiagnosticStage::Invocation;
        invocation.outcome = DiagnosticOutcome::OutcomeUnknown;
        invocation.length = DiagnosticLengthBucket::Empty;
        store.append(invocation, 1).unwrap();
        store.prepare(2).unwrap();
        let preview = store.snapshot(2).preview.unwrap();
        assert!(preview.exact_json.contains("\"outcome_unknown\""));
        let json: serde_json::Value = serde_json::from_str(&preview.exact_json).unwrap();
        assert_eq!(json["manifest"]["contains_content"], false);
        let bundle = DiagnosticBundle::decode(preview.exact_json.as_bytes()).unwrap();
        assert_eq!(bundle.events.len(), 1);
        assert_eq!(bundle.events[0].outcome, DiagnosticOutcome::OutcomeUnknown);
    }

    #[test]
    fn fresh_directory_is_created_and_events_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("diagnostics.json");
        let mut store = DiagnosticsStore::open(path.clone(), 1);
        store.append(event(1), 1).unwrap();
        assert_eq!(DiagnosticsStore::open(path, 2).snapshot(2).event_count, 1);
    }
    #[test]
    fn expiry_retention_and_generation_remove_exact_preview() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = store(&dir);
        store.append(event(1), 1).unwrap();
        store.prepare(2).unwrap();
        assert!(store.snapshot(300002).preview.is_none());
        store.prepare(RETENTION_MS).unwrap();
        assert!(store.snapshot(RETENTION_MS + 1).preview.is_none());
        store.bind_generation(1);
        store.prepare(RETENTION_MS + 2).unwrap();
        store.bind_generation(2);
        assert!(store.snapshot(RETENTION_MS + 3).preview.is_none());
    }
    #[test]
    fn seeded_prompt_key_title_url_and_hash_cannot_enter_allowlist() {
        let secrets = [
            "secret prompt text",
            "sk-secret-provider-key",
            "Private patient title",
            "https://secret.example/patient",
            "target-hash-abc",
        ];
        let valid = serde_json::to_value(event(1)).unwrap();
        for secret in secrets {
            for field in ["message", "prompt", "title", "url", "key", "target_hash"] {
                let mut poisoned = valid.clone();
                poisoned[field] = serde_json::json!(secret);
                assert!(serde_json::from_value::<DiagnosticEvent>(poisoned).is_err());
            }
            let mut poisoned = valid.clone();
            poisoned["request_id"] = serde_json::json!(secret);
            assert!(!serde_json::from_value::<DiagnosticEvent>(poisoned)
                .unwrap()
                .valid());
            let mut poisoned = valid.clone();
            poisoned["outcome"] = serde_json::json!(secret);
            assert!(serde_json::from_value::<DiagnosticEvent>(poisoned).is_err());
        }
        let encoded = serde_json::to_string(&DiagnosticBundle::new(vec![event(1)])).unwrap();
        for secret in secrets {
            assert!(!encoded.contains(secret));
        }
    }
    #[test]
    fn retention_rotation_and_disabled_setting_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = store(&dir);
        for i in 0..MAX_EVENTS + 3 {
            s.events.push_back(event(i as u64));
        }
        s.prune(MAX_EVENTS as u64 + 3);
        assert_eq!(s.events.len(), MAX_EVENTS);
        s.persist().unwrap();
        assert!(fs::metadata(&s.path).unwrap().len() < MAX_BYTES as u64);
        let mut s = DiagnosticsStore::open(s.path.clone(), RETENTION_MS + MAX_EVENTS as u64 + 3);
        assert_eq!(
            s.snapshot(RETENTION_MS + MAX_EVENTS as u64 + 3).event_count,
            0
        );
        s.set_enabled(false).unwrap();
        let s = DiagnosticsStore::open(s.path.clone(), RETENTION_MS * 2);
        assert!(!s.enabled);
        let stored: StoredDiagnostics =
            serde_json::from_slice(&fs::read(&s.path).unwrap()).unwrap();
        assert!(stored.bundle.events.is_empty());
    }
    #[test]
    fn exact_preview_destination_confirmation_and_single_use() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = store(&dir);
        s.append(event(10), 10).unwrap();
        s.prepare(11).unwrap();
        let preview = s.snapshot(11).preview.unwrap();
        let path = dir.path().join("private-person-title.json");
        s.select_destination(&preview.id, Some(path.clone()))
            .unwrap();
        let selected = s.snapshot(11).preview.unwrap();
        assert!(!path.exists());
        assert!(!selected.exact_json.contains("private-person-title"));
        s.confirm(
            &selected.id,
            selected.destination_id.as_deref().unwrap(),
            12,
        )
        .unwrap();
        assert_eq!(fs::read(&path).unwrap(), preview.exact_json.as_bytes());
        assert!(s
            .confirm(
                &selected.id,
                selected.destination_id.as_deref().unwrap(),
                12
            )
            .is_err());
        let bundle = DiagnosticBundle::decode(&fs::read(path).unwrap()).unwrap();
        assert_eq!(bundle.manifest.event_count, 1);
    }
    #[test]
    fn cancel_privacy_clear_and_expiry_prevent_export() {
        for mode in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let mut s = store(&dir);
            s.append(event(1), 1).unwrap();
            s.prepare(2).unwrap();
            let id = s.snapshot(2).preview.unwrap().id;
            let path = dir.path().join("export.json");
            s.select_destination(&id, Some(path.clone())).unwrap();
            let destination = s.snapshot(2).preview.unwrap().destination_id.unwrap();
            match mode {
                0 => s.cancel(),
                1 => s.clear().unwrap(),
                _ => {}
            }
            assert!(s
                .confirm(&id, &destination, if mode == 2 { 300_002 } else { 3 })
                .is_err());
            assert!(!path.exists());
        }
    }
    #[test]
    fn malformed_bundle_disables_recording_and_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.json");
        fs::write(&path, b"{\"prompt\":\"secret\"}").unwrap();
        let mut s = DiagnosticsStore::open(path, 1);
        assert!(!s.enabled);
        assert!(s.fault);
        assert!(s.prepare(1).is_err());
        let mut bundle = DiagnosticBundle::new(vec![event(1)]);
        bundle.manifest.event_count = 2;
        assert!(DiagnosticBundle::decode(&serde_json::to_vec(&bundle).unwrap()).is_err());
    }
    #[test]
    fn failed_rotation_and_disk_full_preserve_last_committed_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.json");
        atomic_write(&path, b"original").unwrap();
        for kind in [
            std::io::ErrorKind::StorageFull,
            std::io::ErrorKind::Interrupted,
        ] {
            let error =
                atomic_write_checked(&path, b"replacement", || Err(std::io::Error::from(kind)))
                    .unwrap_err();
            assert_eq!(error.kind(), kind);
            assert_eq!(fs::read(&path).unwrap(), b"original");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
        let mut s = DiagnosticsStore::open(dir.path().join("later/diagnostics.json"), 1);
        fs::remove_dir(dir.path().join("later")).unwrap();
        assert!(s.append(event(1), 1).is_err());
        assert!(!s.enabled && s.fault);
    }
    #[test]
    fn renderer_cannot_inject_events_paths_or_content_samples() {
        for payload in [
            r#"{"kind":"append","prompt":"secret"}"#,
            r#"{"kind":"confirm","preview_id":"x","destination_id":"y","path":"/tmp/evil"}"#,
            r#"{"kind":"prepare","sample":"secret"}"#,
        ] {
            assert!(decode_command(payload).is_err());
        }
    }
    #[test]
    fn startup_removes_interrupted_local_rotation_temp_without_losing_committed_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = store(&dir);
        s.append(event(1), 1).unwrap();
        let temp = dir
            .path()
            .join(format!(".jargon-diagnostics-{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&temp, b"incomplete diagnostic rotation").unwrap();
        let reopened = DiagnosticsStore::open(s.path.clone(), 2);
        assert!(!temp.exists());
        assert_eq!(reopened.events.len(), 1);
        assert!(!reopened.fault);
    }
}
