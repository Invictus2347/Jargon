//! Local-only speech service. Blocking work belongs on the host's worker pool.
//! No Tauri, OS permissions, capture, text cleanup, network inference or fallback.
mod audio;
mod catalog;
mod hints;
mod install;
pub use hints::{validate_spellings, FrozenRecognitionHints, MAX_HINTS, MAX_HINT_PROMPT_BYTES};
mod worker;
pub use audio::resample_to_16khz;
pub use catalog::{
    ArtifactFormat, NativeCapabilities, SpeechEngine, SpeechModelArtifact, CATALOG, PARAKEET_ID,
    WHISPER_ID,
};
pub use install::{InstallPhase, InstallProgress};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
};
pub use worker::{is_worker_invocation, run_worker};

pub type Result<T> = std::result::Result<T, SpeechError>;
#[derive(Debug, thiserror::Error)]
pub enum SpeechError {
    #[error("Recognition hints exceed the supported spelling or size limits")]
    InvalidHints,
    #[error("Recognition hints contain duplicate or conflicting spellings")]
    ConflictingHints,
    #[error("Unknown speech model: {0}")]
    UnknownModel(String),
    #[error("Speech model operation already running")]
    Busy,
    #[error("Cancelled; no result was published")]
    Cancelled,
    #[error("Select an installed, verified local speech model")]
    NoSelection,
    #[error("Model is not installed: {0}")]
    NotInstalled(String),
    #[error("Unload the model before removing it")]
    ModelInUse,
    #[error("Model is already installed")]
    AlreadyInstalled,
    #[error("Invalid or stale model manifest; remove and reinstall the artifact")]
    StaleManifest,
    #[error("Model checksum verification failed: {0}")]
    HashMismatch(String),
    #[error("Unsafe or unexpected archive entry: {0}")]
    UnsafeArchive(String),
    #[error("Insufficient disk space: need {required} bytes, available {available}")]
    DiskSpace { required: u64, available: u64 },
    #[error("Disk full during model operation")]
    DiskFull,
    #[error("Local model runtime has insufficient memory")]
    InsufficientMemory,
    #[error("Local model runtime failed: {0}")]
    Runtime(String),
    #[error("Invalid mono PCM: expected finite samples in [-1,1], 8–192 kHz, at most 120 seconds")]
    InvalidAudio,
    #[error("Model download failed: {0}")]
    Download(String),
    #[error("Filesystem operation failed: {0}")]
    Io(#[source] std::io::Error),
    #[error("Speech service state is unavailable")]
    StateUnavailable,
    #[error("Local speech operation exceeded its deadline")]
    Timeout,
    #[error("Local speech worker failed: {0}")]
    WorkerCrashed(String),
    #[error("Speech capability is unavailable in this adapter: {0}")]
    UnsupportedCapability(String),
}
impl From<std::io::Error> for SpeechError {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error() == Some(28) {
            Self::DiskFull
        } else {
            Self::Io(e)
        }
    }
}
impl SpeechError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidHints => "invalid_hints",
            Self::ConflictingHints => "conflicting_hints",
            Self::UnknownModel(_) => "unknown_model",
            Self::Busy => "busy",
            Self::Cancelled => "cancelled",
            Self::NoSelection => "no_selection",
            Self::NotInstalled(_) => "not_installed",
            Self::ModelInUse => "model_in_use",
            Self::AlreadyInstalled => "already_installed",
            Self::StaleManifest => "stale_manifest",
            Self::HashMismatch(_) => "hash_mismatch",
            Self::UnsafeArchive(_) => "unsafe_archive",
            Self::DiskSpace { .. } => "insufficient_disk_space",
            Self::DiskFull => "disk_full",
            Self::InsufficientMemory => "insufficient_memory",
            Self::Runtime(_) => "runtime_error",
            Self::InvalidAudio => "invalid_audio",
            Self::Download(_) => "download_error",
            Self::Io(_) => "io_error",
            Self::StateUnavailable => "state_unavailable",
            Self::Timeout => "timeout",
            Self::WorkerCrashed(_) => "worker_crashed",
            Self::UnsupportedCapability(_) => "unsupported_capability",
        }
    }
}

#[derive(Clone, Default)]
pub struct CancellationToken {
    cancelled: Arc<AtomicBool>,
    deadline: Option<Instant>,
}
impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub(crate) fn with_deadline(&self, deadline: Instant) -> Self {
        Self {
            cancelled: self.cancelled.clone(),
            deadline: Some(self.deadline.map_or(deadline, |d| d.min(deadline))),
        }
    }
    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(SpeechError::Cancelled)
        } else if self.deadline.is_some_and(|d| Instant::now() >= d) {
            Err(SpeechError::Timeout)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledModelStatus {
    pub id: String,
    pub installed: bool,
    pub verified: bool,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationStatus {
    pub model_id: String,
    pub phase: String,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeechStatus {
    pub selected_model_id: Option<String>,
    pub loaded_model_id: Option<String>,
    pub models: Vec<InstalledModelStatus>,
    pub operation: Option<OperationStatus>,
    pub selection_error: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Selection {
    schema_version: u32,
    model_id: Option<String>,
}
struct Engine {
    id: String,
    worker: worker::EngineWorker,
}
struct Inner {
    root: PathBuf,
    worker_executable: PathBuf,
    // Process-level file lock prevents two services/processes racing activation.
    _root_lock: fs::File,
    gate: Mutex<()>,
    engine: Mutex<Option<Engine>>,
    selected: Mutex<Option<String>>,
    selection_error: Mutex<Option<String>>,
    operation: Mutex<Option<OperationStatus>>,
    integrity_faults: Mutex<std::collections::HashMap<String, String>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        // Kill/reap before releasing storage authority. Explicit unlock avoids
        // retaining flock in another thread's transient fork-before-exec fd.
        match self.engine.get_mut() {
            Ok(engine) => *engine = None,
            Err(poisoned) => *poisoned.into_inner() = None,
        }
        let _ = fs2::FileExt::unlock(&self._root_lock);
    }
}
#[derive(Clone)]
pub struct SpeechService {
    inner: Arc<Inner>,
}
pub(crate) struct Operation<'a> {
    service: &'a SpeechService,
    _guard: MutexGuard<'a, ()>,
}
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        if let Ok(mut o) = self.service.inner.operation.lock() {
            *o = None;
        }
    }
}
fn lock<T>(m: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    m.lock().map_err(|_| SpeechError::StateUnavailable)
}
fn runtime_error(e: impl ToString) -> SpeechError {
    let s = e.to_string();
    let lower = s.to_lowercase();
    if lower.contains("allocate") || lower.contains("out of memory") || lower.contains("bad_alloc")
    {
        SpeechError::InsufficientMemory
    } else {
        SpeechError::Runtime(s)
    }
}
impl SpeechService {
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        Self::with_worker_executable(root, std::env::current_exe()?)
    }
    pub fn with_worker_executable(
        root: impl AsRef<Path>,
        worker_executable: impl AsRef<Path>,
    ) -> Result<Self> {
        fs::create_dir_all(root.as_ref())?;
        if fs::symlink_metadata(root.as_ref())?
            .file_type()
            .is_symlink()
        {
            return Err(SpeechError::UnsafeArchive("symlinked model root".into()));
        }
        let root = fs::canonicalize(root)?;
        let lockpath = root.join("service.lock");
        install::reject_symlink(&lockpath)?;
        let root_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lockpath)?;
        fs2::FileExt::try_lock_exclusive(&root_lock).map_err(|_| SpeechError::Busy)?;
        // A crashed install can only leave staging; it never replaces the current model.
        // Only models still to be installed can use a partial download.
        let pinned: Vec<&str> = CATALOG
            .iter()
            .filter(|artifact| !root.join(artifact.id).exists())
            .map(|artifact| artifact.sha256)
            .collect();
        install::clear_staging(&root.join("staging"), &pinned)?;
        let selection = root.join("selection.json");
        install::reject_symlink(&selection)?;
        let (selected, selection_error) = if selection.exists() {
            let parsed = if fs::metadata(&selection)?.len() > 8192 {
                Err(SpeechError::StaleManifest)
            } else {
                serde_json::from_slice::<Selection>(&fs::read(&selection)?)
                    .map_err(|_| SpeechError::StaleManifest)
            };
            match parsed.and_then(|s| {
                if s.schema_version != 1 {
                    return Err(SpeechError::StaleManifest);
                }
                if let Some(ref id) = s.model_id {
                    Self::artifact(id)?;
                }
                Ok(s.model_id)
            }) {
                Ok(id) => (id, None),
                Err(e) => (None, Some(e.code().to_owned())),
            }
        } else {
            (None, None)
        };
        Ok(Self {
            inner: Arc::new(Inner {
                root,
                worker_executable: worker_executable.as_ref().to_owned(),
                _root_lock: root_lock,
                gate: Mutex::new(()),
                engine: Mutex::new(None),
                selected: Mutex::new(selected),
                selection_error: Mutex::new(selection_error),
                operation: Mutex::new(None),
                integrity_faults: Mutex::new(std::collections::HashMap::new()),
            }),
        })
    }
    pub fn catalog(&self) -> &'static [SpeechModelArtifact] {
        &CATALOG
    }
    pub(crate) fn artifact(id: &str) -> Result<&'static SpeechModelArtifact> {
        CATALOG
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| SpeechError::UnknownModel(id.into()))
    }
    pub(crate) fn begin(&self, id: &str, phase: &str) -> Result<Operation<'_>> {
        let guard = self.inner.gate.try_lock().map_err(|_| SpeechError::Busy)?;
        *lock(&self.inner.operation)? = Some(OperationStatus {
            model_id: id.into(),
            phase: phase.into(),
        });
        Ok(Operation {
            service: self,
            _guard: guard,
        })
    }
    pub(crate) fn model_path(&self, id: &str) -> PathBuf {
        self.inner.root.join(id)
    }
    pub fn status(&self) -> Result<SpeechStatus> {
        let selected_model_id = lock(&self.inner.selected)?.clone();
        let operation = lock(&self.inner.operation)?.clone();
        let loaded_model_id = match self.inner.engine.try_lock() {
            Ok(mut e) => {
                if e.as_ref().is_some_and(|engine| !engine.worker.is_running()) {
                    *e = None;
                }
                e.as_ref().map(|x| x.id.clone())
            }
            Err(_) => operation
                .as_ref()
                .filter(|o| o.phase == "transcribing")
                .map(|o| o.model_id.clone()),
        };
        let integrity_faults = lock(&self.inner.integrity_faults)?;
        let models = CATALOG
            .iter()
            .map(|m| {
                let path = self.model_path(m.id);
                let installed = path.exists();
                let validation = if installed {
                    install::validate_manifest(&path, m)
                } else {
                    Err(SpeechError::NotInstalled(m.id.into()))
                };
                InstalledModelStatus {
                    id: m.id.into(),
                    installed,
                    verified: validation.is_ok() && !integrity_faults.contains_key(m.id),
                    error: integrity_faults
                        .get(m.id)
                        .cloned()
                        .or_else(|| validation.err().map(|e| e.code().into())),
                }
            })
            .collect();
        Ok(SpeechStatus {
            selected_model_id,
            loaded_model_id,
            models,
            operation,
            selection_error: lock(&self.inner.selection_error)?.clone(),
        })
    }
    fn save_selection(&self, id: Option<&str>) -> Result<()> {
        let bytes = serde_json::to_vec(&Selection {
            schema_version: 1,
            model_id: id.map(str::to_owned),
        })
        .map_err(|_| SpeechError::StateUnavailable)?;
        install::atomic_file(&self.inner.root, "selection.json", &bytes)?;
        *lock(&self.inner.selected)? = id.map(str::to_owned);
        *lock(&self.inner.selection_error)? = None;
        Ok(())
    }
    fn verify_model(
        &self,
        id: &str,
        artifact: &SpeechModelArtifact,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let result = install::verify_installed(&self.model_path(id), artifact, cancel);
        let mut faults = lock(&self.inner.integrity_faults)?;
        match &result {
            Ok(()) => {
                faults.remove(id);
            }
            Err(e) if !matches!(e, SpeechError::Cancelled | SpeechError::Timeout) => {
                faults.insert(id.into(), e.code().into());
            }
            Err(_) => {}
        };
        result
    }
    /// Validate the selected adapter's real native prompt support and bounds.
    pub fn validate_initial_prompt(&self, id: &str, prompt: Option<&str>) -> Result<()> {
        hints::validate_prompt(id, prompt)
    }
    pub fn select(&self, id: &str) -> Result<()> {
        let artifact = Self::artifact(id)?;
        let _op = self.begin(id, "selecting")?;
        self.verify_model(
            id,
            artifact,
            &CancellationToken::new().with_deadline(Instant::now() + Duration::from_secs(60)),
        )?;
        // Selection changes only on explicit action; loaded old engine is released.
        *lock(&self.inner.engine)? = None;
        self.save_selection(Some(id))
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        let artifact = Self::artifact(id)?;
        let _op = self.begin(id, "removing")?;
        if lock(&self.inner.engine)?
            .as_ref()
            .is_some_and(|e| e.id == id)
        {
            return Err(SpeechError::ModelInUse);
        }
        let path = self.model_path(id);
        install::reject_symlink(&path)?;
        let partial = install::partial_path(&self.inner.root.join("staging"), artifact.sha256);
        if let Err(error) = fs::remove_file(partial) {
            if error.kind() != std::io::ErrorKind::NotFound {
                return Err(error.into());
            }
        }
        if !path.exists() {
            return Err(SpeechError::NotInstalled(id.into()));
        }
        // Persist deselection first: a crash can leave an unselected artifact,
        // never a selected directory that has been partially deleted.
        let is_selected = lock(&self.inner.selected)?.as_deref() == Some(id);
        if is_selected {
            self.save_selection(None)?;
        }
        fs::remove_dir_all(path)?;
        lock(&self.inner.integrity_faults)?.remove(id);
        Ok(())
    }
    pub fn load(&self) -> Result<()> {
        self.load_with_cancel(&CancellationToken::new())
    }
    pub fn load_with_cancel(&self, cancel: &CancellationToken) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let cancel = cancel.with_deadline(deadline);
        cancel.check()?;
        let _op = self.begin("", "loading")?;
        let id = lock(&self.inner.selected)?
            .clone()
            .ok_or(SpeechError::NoSelection)?;
        if let Some(o) = lock(&self.inner.operation)?.as_mut() {
            o.model_id = id.clone();
        }
        let mut engine = lock(&self.inner.engine)?;
        if engine.as_ref().is_some_and(|e| !e.worker.is_running()) {
            *engine = None;
        }
        if engine.as_ref().is_some_and(|e| e.id == id) {
            cancel.check()?;
            return Ok(());
        }
        let loading = Instant::now();
        self.verify_model(&id, Self::artifact(&id)?, &cancel)?;
        cancel.check()?;
        let worker = worker::EngineWorker::load(
            &self.inner.worker_executable,
            &self.model_path(&id),
            &id,
            &cancel,
            deadline.saturating_duration_since(Instant::now()),
        )?;
        cancel.check()?;
        jargon_latency::record(jargon_latency::Span::ModelLoad, loading);
        *engine = Some(Engine { id, worker });
        Ok(())
    }
    pub fn unload(&self) -> Result<()> {
        let _op = self.begin("", "unloading")?;
        *lock(&self.inner.engine)? = None;
        Ok(())
    }
    pub fn transcribe(
        &self,
        samples: &[f32],
        native_sample_rate: u32,
        cancel: &CancellationToken,
    ) -> Result<String> {
        self.transcribe_frozen(samples, native_sample_rate, cancel, None)
    }
    /// Root freezes hints at Begin and reuses the same value for retained-audio
    /// retries. A selected engine change cannot silently reinterpret that value.
    pub fn transcribe_with_hints(
        &self,
        samples: &[f32],
        native_sample_rate: u32,
        cancel: &CancellationToken,
        hints: &FrozenRecognitionHints,
    ) -> Result<String> {
        self.transcribe_frozen(samples, native_sample_rate, cancel, Some(hints))
    }
    fn transcribe_frozen(
        &self,
        samples: &[f32],
        native_sample_rate: u32,
        cancel: &CancellationToken,
        hints: Option<&FrozenRecognitionHints>,
    ) -> Result<String> {
        let seconds = if native_sample_rate == 0 {
            0.0
        } else {
            samples.len() as f64 / native_sample_rate as f64
        };
        let budget = Duration::from_secs_f64((seconds * 2.0 + 5.0).clamp(10.0, 60.0));
        let deadline = Instant::now() + budget;
        let cancel = cancel.with_deadline(deadline);
        cancel.check()?;
        let _op = self.begin("", "transcribing")?;
        let id = lock(&self.inner.selected)?
            .clone()
            .ok_or(SpeechError::NoSelection)?;
        if let Some(o) = lock(&self.inner.operation)?.as_mut() {
            o.model_id = id.clone();
        }
        let empty;
        let hints = match hints {
            Some(hints) if hints.model_id() == id => hints,
            Some(_) => {
                return Err(SpeechError::UnsupportedCapability(
                    "frozen_hint_engine_changed".into(),
                ))
            }
            None => {
                empty = FrozenRecognitionHints::new(&id, &[])?;
                &empty
            }
        };
        let mut engine = lock(&self.inner.engine)?;
        let result = (|| {
            let resampled = Instant::now();
            let audio = resample_to_16khz(samples, native_sample_rate, &cancel)?;
            jargon_latency::record(jargon_latency::Span::AsrResample, resampled);
            let loaded = engine.as_mut().filter(|e| e.id == id).ok_or_else(|| {
                SpeechError::Runtime("Selected speech model is not loaded".into())
            })?;
            cancel.check()?;
            let inferred = Instant::now();
            let text = loaded.worker.transcribe(
                &audio,
                hints,
                &cancel,
                deadline.saturating_duration_since(Instant::now()),
            )?;
            jargon_latency::record(jargon_latency::Span::AsrInfer, inferred);
            cancel.check()?;
            Ok(text)
        })();
        if result.is_err() {
            *engine = None;
        }
        result
    }
}
