use crate::{
    catalog, check, install, run,
    worker::{self, Launch, ManagedChild},
    CancellationToken, Error, HeavyKind, InferenceLease, InstallPhase, InstallProgress,
    LocalPreparation, LocalResponse, PreparedLocal, Result, SharedInferenceGate,
};
use jargon_compose::{ComposeRequestV1, Connection, Identity, PolicyStamp};
use jargon_local_endpoint::{ConnectionProfile, LocalEndpointService};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::OpenOptionsExt;
use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, OwnedMutexGuard},
    time::Instant,
};
pub use worker::ResourceReceipt;
fn lock<T>(m: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    m.lock().map_err(|_| Error::State)
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStatus {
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
pub struct BundledSnapshot {
    pub schema_version: u32,
    pub selected_model_id: Option<String>,
    pub loaded_model_id: Option<String>,
    pub models: Vec<ModelStatus>,
    pub operation: Option<OperationStatus>,
    pub resources: Option<ResourceReceipt>,
    pub selection_error: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    schema_version: u32,
    model_id: Option<String>,
}
struct Engine {
    model_id: String,
    child: ManagedChild,
    endpoint: Arc<LocalEndpointService>,
    _directory: tempfile::TempDir,
    _lease: InferenceLease,
    attempt: Mutex<Option<CancellationToken>>,
}
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.endpoint.disconnect();
        self.child.kill();
    }
}
struct State {
    selected: Option<String>,
    selection_error: Option<String>,
    engine: Option<Arc<Engine>>,
    operation: Option<OperationStatus>,
    cancel: Option<CancellationToken>,
    last_resources: Option<ResourceReceipt>,
}
struct Inner {
    root: PathBuf,
    worker: PathBuf,
    _root_lock: File,
    gate: SharedInferenceGate,
    operation: Arc<AsyncMutex<()>>,
    state: Mutex<State>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Ok(s) = self.state.get_mut() {
            s.engine = None;
        }
        let _ = fs2::FileExt::unlock(&self._root_lock);
    }
}
#[derive(Clone)]
pub struct BundledRewriteService {
    inner: Arc<Inner>,
}
struct Operation {
    inner: Arc<Inner>,
    _guard: OwnedMutexGuard<()>,
}
impl Drop for Operation {
    fn drop(&mut self) {
        if let Ok(mut s) = self.inner.state.lock() {
            s.operation = None;
            s.cancel = None;
        }
    }
}
impl BundledRewriteService {
    pub fn new(root: impl AsRef<Path>, gate: SharedInferenceGate) -> Result<Self> {
        Self::with_worker_executable(root, std::env::current_exe()?, gate)
    }
    pub fn with_worker_executable(
        root: impl AsRef<Path>,
        worker: impl AsRef<Path>,
        gate: SharedInferenceGate,
    ) -> Result<Self> {
        if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            return Err(Error::UnsupportedPlatform);
        }
        let root = root.as_ref().to_path_buf();
        if !root.is_absolute() {
            return Err(Error::UnsafePath);
        }
        install::private_dir(&root)?;
        let lp = root.join(".lock");
        install::safe(&lp)?;
        let root_lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(lp)?;
        fs2::FileExt::try_lock_exclusive(&root_lock).map_err(|_| Error::Busy)?;
        // Only models still to be installed can use a partial download.
        let wanted: Vec<_> = catalog::CATALOG
            .iter()
            .filter(|p| !root.join(p.id).exists())
            .collect();
        let pinned: Vec<&str> = wanted
            .iter()
            .map(|p| p.sha256)
            .chain((!wanted.is_empty()).then_some(catalog::RUNTIME_HASH))
            .collect();
        install::clear_staging(&root.join("staging"), &pinned)?;
        let mut selected = None;
        let mut selection_error = None;
        let file = root.join("selection.json");
        install::safe(&file)?;
        if file.exists() {
            let parsed = if fs::metadata(&file)?.len() <= 4096 {
                serde_json::from_slice::<Selection>(&fs::read(&file)?).ok()
            } else {
                None
            };
            match parsed {
                Some(s)
                    if s.schema_version == 1
                        && s.model_id
                            .as_ref()
                            .is_none_or(|id| catalog::profile(id).is_ok()) =>
                {
                    selected = s.model_id
                }
                _ => selection_error = Some("selection_recovery_required".into()),
            }
        }
        let worker = worker.as_ref().to_path_buf();
        if !worker.is_absolute() {
            return Err(Error::UnsafePath);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                root,
                worker,
                _root_lock: root_lock,
                gate,
                operation: Arc::new(AsyncMutex::new(())),
                state: Mutex::new(State {
                    selected,
                    selection_error,
                    engine: None,
                    operation: None,
                    cancel: None,
                    last_resources: None,
                }),
            }),
        })
    }
    pub fn catalog(&self) -> &'static [catalog::ModelProfile] {
        &catalog::CATALOG
    }
    fn begin(&self, id: &str, phase: &str, cancel: CancellationToken) -> Result<Operation> {
        let guard = self
            .inner
            .operation
            .clone()
            .try_lock_owned()
            .map_err(|_| Error::Busy)?;
        let mut s = lock(&self.inner.state)?;
        s.operation = Some(OperationStatus {
            model_id: id.into(),
            phase: phase.into(),
        });
        s.cancel = Some(cancel);
        Ok(Operation {
            inner: self.inner.clone(),
            _guard: guard,
        })
    }
    fn phase(&self, phase: InstallPhase) {
        if let Ok(mut s) = self.inner.state.lock() {
            if let Some(o) = &mut s.operation {
                o.phase = format!("{phase:?}").to_lowercase();
            }
        }
    }
    pub fn snapshot(&self) -> Result<BundledSnapshot> {
        let s = lock(&self.inner.state)?;
        let mut models = vec![];
        for p in &catalog::CATALOG {
            let result = install::validate(&self.inner.root.join(p.id), p);
            models.push(ModelStatus {
                id: p.id.into(),
                installed: self.inner.root.join(p.id).exists(),
                verified: result.is_ok(),
                error: result.err().map(|e| e.to_string()),
            });
        }
        Ok(BundledSnapshot {
            schema_version: 1,
            selected_model_id: s.selected.clone(),
            loaded_model_id: s
                .engine
                .as_ref()
                .filter(|e| e.child.poll().is_ok())
                .map(|e| e.model_id.clone()),
            models,
            operation: s.operation.clone(),
            resources: s
                .engine
                .as_ref()
                .map(|e| e.child.resources())
                .or_else(|| s.last_resources.clone()),
            selection_error: s.selection_error.clone(),
        })
    }
    fn save_selection(&self, id: Option<&str>) -> Result<()> {
        install::atomic(
            &self.inner.root,
            "selection.json",
            &serde_json::to_vec(&Selection {
                schema_version: 1,
                model_id: id.map(str::to_owned),
            })
            .map_err(|_| Error::State)?,
        )?;
        let mut s = lock(&self.inner.state)?;
        s.selected = id.map(str::to_owned);
        s.selection_error = None;
        Ok(())
    }
    pub fn select(&self, id: &str) -> Result<()> {
        let _op = self.begin(id, "selecting", CancellationToken::new())?;
        let p = catalog::profile(id)?;
        install::validate(&self.inner.root.join(id), p)?;
        if lock(&self.inner.state)?.engine.is_some() {
            return Err(Error::ModelInUse);
        }
        self.save_selection(Some(id))
    }
    pub fn clear_selection(&self) -> Result<()> {
        let _op = self.begin("", "selecting", CancellationToken::new())?;
        if lock(&self.inner.state)?.engine.is_some() {
            return Err(Error::ModelInUse);
        }
        self.save_selection(None)
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        let _op = self.begin(id, "removing", CancellationToken::new())?;
        let p = catalog::profile(id)?;
        if lock(&self.inner.state)?
            .engine
            .as_ref()
            .is_some_and(|e| e.model_id == id)
        {
            return Err(Error::ModelInUse);
        }
        let path = self.inner.root.join(id);
        install::safe(&path)?;
        install::discard(&install::partial(
            &self.inner.root.join("staging"),
            p.sha256,
        ))?;
        if lock(&self.inner.state)?.selected.as_deref() == Some(id) {
            self.save_selection(None)?;
        }
        if path.exists() {
            fs::remove_dir_all(path)?;
        }
        Ok(())
    }
    pub fn cancel_current(&self) -> Result<()> {
        {
            let s = lock(&self.inner.state)?;
            if let Some(c) = &s.cancel {
                c.cancel();
            }
            if let Some(e) = &s.engine {
                if let Some(c) = lock(&e.attempt)?.as_ref() {
                    c.cancel();
                }
                e.endpoint.disconnect()?;
                e.child.kill();
            }
        }
        self.clear_engine()
    }
    fn clear_engine(&self) -> Result<()> {
        let engine = {
            let mut s = lock(&self.inner.state)?;
            if let Some(e) = &s.engine {
                s.last_resources = Some(e.child.resources());
            }
            s.engine.take()
        };
        drop(engine);
        Ok(())
    }
    pub fn unload(&self) -> Result<()> {
        let _op = self.begin("", "unloading", CancellationToken::new())?;
        self.clear_engine()
    }
    async fn install(
        &self,
        id: &str,
        sources: Option<(&Path, &Path)>,
        cancel: &CancellationToken,
        progress: &(impl Fn(InstallProgress) + Send + Sync),
    ) -> Result<()> {
        let p = catalog::profile(id)?;
        let _op = self.begin(id, "installing", cancel.clone())?;
        check(cancel)?;
        let target = self.inner.root.join(id);
        install::safe(&target)?;
        if target.exists() {
            return Err(Error::AlreadyInstalled);
        }
        if fs2::available_space(&self.inner.root)? < p.download_bytes + 256 * 1024 * 1024 {
            return Err(Error::DiskSpace);
        }
        let staging = self.inner.root.join("staging");
        let stage = tempfile::Builder::new()
            .prefix("install-")
            .tempdir_in(&staging)?;
        install::private_dir(stage.path())?;
        let (archive, model) = if sources.is_some() {
            (
                stage.path().join("runtime.tar.gz"),
                stage.path().join("model.gguf"),
            )
        } else {
            (
                install::partial(&staging, catalog::RUNTIME_HASH),
                install::partial(&staging, p.sha256),
            )
        };
        let emit = |phase: InstallPhase, n, total| {
            self.phase(phase.clone());
            progress(InstallProgress {
                model_id: id.into(),
                phase,
                completed_bytes: n,
                total_bytes: total,
            });
        };
        if let Some((runtime_path, model_path)) = sources {
            install::copy(
                runtime_path,
                &archive,
                catalog::RUNTIME_BYTES,
                cancel,
                &|n| emit(InstallPhase::Copying, n, catalog::RUNTIME_BYTES),
            )
            .await?;
            install::copy(model_path, &model, p.download_bytes, cancel, &|n| {
                emit(InstallPhase::Copying, n, p.download_bytes)
            })
            .await?;
        } else {
            install::download(
                catalog::RUNTIME_URL,
                &archive,
                catalog::RUNTIME_BYTES,
                cancel,
                &|n| emit(InstallPhase::Downloading, n, catalog::RUNTIME_BYTES),
            )
            .await?;
            install::download(p.download_url, &model, p.download_bytes, cancel, &|n| {
                emit(InstallPhase::Downloading, n, p.download_bytes)
            })
            .await?;
        }
        emit(
            InstallPhase::Verifying,
            0,
            p.download_bytes + catalog::RUNTIME_BYTES,
        );
        install::verified(&archive, catalog::RUNTIME_HASH, cancel).await?;
        install::verified(&model, p.sha256, cancel).await?;
        let mut magic = [0; 4];
        use std::io::Read;
        File::open(&model)?.read_exact(&mut magic)?;
        if &magic != b"GGUF" {
            return Err(Error::Integrity);
        }
        emit(InstallPhase::Extracting, 0, catalog::RUNTIME_BYTES);
        let runtime = stage.path().join("runtime");
        let c = cancel.clone();
        let a = archive.clone();
        tokio::task::spawn_blocking(move || install::extract(&a, &runtime, &c))
            .await
            .map_err(|_| Error::State)??;
        fs::remove_file(archive)?;
        install::atomic(stage.path(), "MODEL-LICENSE", p.license_text())?;
        install::manifest(stage.path(), p)?;
        check(cancel)?;
        emit(InstallPhase::Activating, 0, 1);
        // A downloaded model moves into the stage only now. If the activation
        // below fails, the stage is deleted with it and the model downloads again.
        if sources.is_none() {
            fs::rename(&model, stage.path().join("model.gguf"))?;
        }
        fs::rename(stage.path(), &target)?;
        File::open(&self.inner.root)?.sync_all()?;
        emit(InstallPhase::Activating, 1, 1);
        Ok(())
    }
    pub async fn install_download(
        &self,
        id: &str,
        cancel: &CancellationToken,
        progress: impl Fn(InstallProgress) + Send + Sync,
    ) -> Result<()> {
        self.install(id, None, cancel, &progress).await
    }
    pub async fn import_files(
        &self,
        id: &str,
        runtime_archive: &Path,
        model_file: &Path,
        cancel: &CancellationToken,
        progress: impl Fn(InstallProgress) + Send + Sync,
    ) -> Result<()> {
        self.install(id, Some((runtime_archive, model_file)), cancel, &progress)
            .await
    }
    pub async fn load(&self, cancel: CancellationToken) -> Result<BundledSnapshot> {
        let _op = self.begin("", "loading", cancel.clone())?;
        let deadline = Instant::now() + Duration::from_secs(60);
        check(&cancel)?;
        let id = lock(&self.inner.state)?
            .selected
            .clone()
            .ok_or(Error::NoSelection)?;
        let p = catalog::profile(&id)?;
        if let Some(op) = &mut lock(&self.inner.state)?.operation {
            op.model_id = id.clone();
        }
        let existing = lock(&self.inner.state)?.engine.clone();
        if let Some(engine) = existing {
            if engine.model_id == id && engine.child.poll().is_ok() {
                drop(_op);
                return self.snapshot();
            }
            return Err(Error::ModelInUse);
        }
        let lease = self.inner.gate.try_acquire(HeavyKind::Compose)?;
        if worker::pressure()? >= worker::CRITICAL_PRESSURE {
            return Err(Error::MemoryPressure);
        }
        let root = self.inner.root.join(&id);
        if let Err(error) = run(&cancel, deadline, install::verify(&root, p, &cancel)).await {
            if matches!(error, Error::Integrity) {
                // Preserve a discovered integrity failure across snapshots/restarts until reinstall.
                let _ = install::record_integrity_failure(&root);
            }
            return Err(error);
        }
        let dir = tempfile::Builder::new()
            .prefix("jargon-llm-")
            .tempdir_in("/private/tmp")?;
        install::private_dir(dir.path())?;
        let socket = dir.path().join("model.sock");
        let child = ManagedChild::spawn(
            &self.inner.worker,
            &Launch {
                model_id: id.clone(),
                model_root: root,
                socket: socket.clone(),
            },
        )?;
        let result = run(&cancel, deadline, async {
            loop {
                child.poll()?;
                if socket.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let endpoint = Arc::new(LocalEndpointService::for_private_unix_socket(&socket)?);
            let profile = ConnectionProfile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: p.revision,
                origin: "http://127.0.0.1".into(),
                model: id.clone(),
                output_tokens: p.output_tokens,
                route_consent_reference: format!("explicit-bundled-selection:{}", p.id),
                protocol: Default::default(),
            };
            loop {
                child.poll()?;
                match endpoint.connect(profile.clone(), cancel.clone()).await {
                    Ok(_) => break,
                    Err(
                        jargon_local_endpoint::EndpointError::ServerUnavailable
                        | jargon_local_endpoint::EndpointError::ConnectionLost,
                    ) => tokio::time::sleep(Duration::from_millis(25)).await,
                    Err(e) => return Err(e.into()),
                }
            }
            child.poll()?;
            Ok(endpoint)
        })
        .await;
        let endpoint = match result {
            Ok(e) => e,
            Err(error) => {
                lock(&self.inner.state)?.last_resources = Some(child.resources());
                return Err(error);
            }
        };
        self.publish_engine(&cancel, || {
            child.mark_ready();
            Engine {
                model_id: id,
                child,
                endpoint,
                _directory: dir,
                _lease: lease,
                attempt: Mutex::new(None),
            }
        })?;
        drop(_op);
        self.snapshot()
    }
    fn publish_engine(
        &self,
        cancel: &CancellationToken,
        build: impl FnOnce() -> Engine,
    ) -> Result<()> {
        // cancel_current uses this same lock, so cancellation and publication cannot cross.
        let mut state = lock(&self.inner.state)?;
        check(cancel)?;
        state.engine = Some(Arc::new(build()));
        Ok(())
    }
    fn engine(&self) -> Result<Arc<Engine>> {
        let e = lock(&self.inner.state)?
            .engine
            .clone()
            .ok_or(Error::NotInstalled)?;
        e.child.poll()?;
        Ok(e)
    }
    pub fn connection(&self) -> Result<Connection> {
        Ok(self.engine()?.endpoint.connection()?)
    }
    pub async fn prepare(
        &self,
        mut request: ComposeRequestV1,
        identity: &Identity,
        policy: &PolicyStamp,
        cancel: CancellationToken,
    ) -> Result<LocalPreparation> {
        let _op = self.begin("", "preparing", cancel.clone())?;
        request.controls.level = crate::route_level(request.controls.level);
        let e = self.engine()?;
        *lock(&e.attempt)? = Some(cancel.clone());
        let result = e
            .endpoint
            .prepare(request, identity, policy, cancel)
            .await
            .map_err(Error::from);
        if result.is_err() {
            let result = match e.child.poll() {
                Err(Error::MemoryPressure) => Err(Error::MemoryPressure),
                Err(Error::MemoryMonitorUnavailable) => Err(Error::MemoryMonitorUnavailable),
                _ => result,
            };
            e.endpoint.disconnect()?;
            e.child.kill();
            self.clear_engine()?;
            return result;
        }
        result
    }
    pub async fn dispatch(&self, prepared: PreparedLocal) -> Result<LocalResponse> {
        let e = self.engine()?;
        let cancel = lock(&e.attempt)?.clone().ok_or(Error::State)?;
        let _op = self.begin(&e.model_id, "generating", cancel)?;
        let result = e.endpoint.dispatch(prepared).await.map_err(Error::from);
        if result.is_err() {
            let result = match e.child.poll() {
                Err(Error::MemoryPressure) => Err(Error::MemoryPressure),
                Err(Error::MemoryMonitorUnavailable) => Err(Error::MemoryMonitorUnavailable),
                _ => result,
            };
            e.endpoint.disconnect()?;
            e.child.kill();
            self.clear_engine()?;
            return result;
        }
        e.child.poll()?;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_load_cannot_publish_after_final_readiness() {
        let dir = tempfile::tempdir_in("/private/tmp").unwrap();
        let service = BundledRewriteService::new(dir.path(), SharedInferenceGate::new()).unwrap();
        let cancel = CancellationToken::new();
        let _operation = service
            .begin("synthetic", "loading", cancel.clone())
            .unwrap();
        service.cancel_current().unwrap();
        assert_eq!(
            service.publish_engine(&cancel, || panic!("cancelled engine published")),
            Err(Error::Cancelled)
        );
        assert!(service.inner.state.lock().unwrap().engine.is_none());
    }
}
