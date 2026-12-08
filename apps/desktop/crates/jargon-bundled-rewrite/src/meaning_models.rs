//! Term-matching ("meaning") models: small static embedding models the user may
//! download from Minish Lab on huggingface.co, pinned by revision, byte size and
//! SHA-256 like the rewriting models. Nothing downloads without an explicit
//! request. The selected model loads off the calling thread and is installed
//! into `jargon_compose::meaning`, so every later compilation on every route uses
//! it; with none selected, cue selection is the exact-trigger matcher alone.
use crate::{check, install, CancellationToken, Error};
use jargon_compose::meaning::{self as compose_meaning, MeaningIndex, StaticModel};
use ring::digest::{Context, SHA256};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use ts_rs::TS;

/// One pinned file of a meaning model.
#[derive(Debug, Clone, Copy)]
pub struct MeaningFile {
    /// The name the file is stored under, as in the publisher's repository.
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// A downloadable meaning model: a tokenizer and an embedding table.
#[derive(Debug, Clone, Copy)]
pub struct MeaningProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub revision: u32,
    pub source_revision: &'static str,
    pub license: &'static str,
    /// Approximate resident size once loaded (int8 rows).
    pub memory_bytes: u64,
    pub files: [MeaningFile; 2],
    /// The classifier trained for this model on the bundled vocabulary, made
    /// by `eval/jargon/meaning/train_head.py`. Bundled with the app.
    pub head: &'static [u8],
}

impl MeaningProfile {
    pub fn download_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

pub const MEANING_SMALL_ID: &str = "potion-base-8m-v1";
pub const MEANING_LARGE_ID: &str = "potion-base-32m-v1";
const TOKENIZER: &str = "tokenizer.json";
const WEIGHTS: &str = "model.safetensors";
/// License text retained beside the downloaded files.
const LICENSE: &[u8] = include_bytes!("mit-minishlab.txt");

/// Both entries are MIT-licensed lookup tables that run on any Mac without a
/// GPU. Jargon downloads them from the publisher; it never redistributes them.
pub const MEANING_CATALOG: [MeaningProfile; 2] = [
    MeaningProfile {
        id: MEANING_SMALL_ID,
        name: "Small",
        summary: "Quick to download. Recognizes some rephrased terms",
        revision: 1,
        source_revision: "bf8b056651a2c21b8d2565580b8569da283cab23",
        license: "MIT",
        memory_bytes: 8_000_000,
        files: [
            MeaningFile {
                name: WEIGHTS,
                url: "https://huggingface.co/minishlab/potion-base-8M/resolve/bf8b056651a2c21b8d2565580b8569da283cab23/model.safetensors",
                bytes: 30_236_760,
                sha256: "f65d0f325faadc1e121c319e2faa41170d3fa07d8c89abd48ca5358d9a223de2",
            },
            MeaningFile {
                name: TOKENIZER,
                url: "https://huggingface.co/minishlab/potion-base-8M/resolve/bf8b056651a2c21b8d2565580b8569da283cab23/tokenizer.json",
                bytes: 683_666,
                sha256: "e67e803f624fb4d67dea1c730d06e1067e1b14d830e2c2202569e3ef0f70bb50",
            },
        ],
        head: include_bytes!("meaning_heads/potion-base-8m-v1.jmh"),
    },
    MeaningProfile {
        id: MEANING_LARGE_ID,
        name: "Large",
        summary: "Recognizes more rephrased terms than Small",
        revision: 1,
        source_revision: "1e5a03f8eeb2c98b928fbbd846f22f816360919f",
        license: "MIT",
        memory_bytes: 32_000_000,
        files: [
            MeaningFile {
                name: WEIGHTS,
                url: "https://huggingface.co/minishlab/potion-base-32M/resolve/1e5a03f8eeb2c98b928fbbd846f22f816360919f/model.safetensors",
                bytes: 129_210_456,
                sha256: "99f6c33204c9231a7391871b7a3c91409b532c8f587a9ea44fc282303d8dec28",
            },
            MeaningFile {
                name: TOKENIZER,
                url: "https://huggingface.co/minishlab/potion-base-32M/resolve/1e5a03f8eeb2c98b928fbbd846f22f816360919f/tokenizer.json",
                bytes: 1_493_150,
                sha256: "7d75cbc54318138807c401b0f0c9721117c628b39de8e8e0edb6cb17e0ee7d18",
            },
        ],
        head: include_bytes!("meaning_heads/potion-base-32m-v1.jmh"),
    },
];

/// Why a meaning model could not be downloaded, selected or loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum MeaningError {
    UnknownModel,
    NotDownloaded,
    Busy,
    Cancelled,
    Timeout,
    Download,
    Integrity,
    DiskSpace,
    DiskFull,
    UnsafePath,
    Io,
    State,
    /// The files verified but the model in them was rejected.
    Model(String),
}

impl std::fmt::Display for MeaningError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::UnknownModel => "That term-matching model is not one Jargon offers.",
            Self::NotDownloaded => "Download the term-matching model first.",
            Self::Busy => "A term-matching download is already running.",
            Self::Cancelled => "Cancelled. Nothing changed.",
            Self::Timeout => "The download took too long. Try again.",
            Self::Download => "The download failed. Check your connection and try again.",
            Self::Integrity => {
                "The term-matching files did not match. Remove the model and download it again."
            }
            Self::DiskSpace | Self::DiskFull => {
                "Not enough disk space. Free some up and try again."
            }
            Self::UnsafePath => "The term-matching model folder is not safe to use.",
            Self::Io => "Could not read or write the term-matching model files.",
            Self::State => "Term matching is unavailable right now.",
            Self::Model(why) => return write!(f, "The term-matching model could not load: {why}."),
        };
        f.write_str(text)
    }
}

impl std::error::Error for MeaningError {}

impl From<Error> for MeaningError {
    fn from(e: Error) -> Self {
        match e {
            Error::UnknownModel => Self::UnknownModel,
            Error::NotInstalled => Self::NotDownloaded,
            Error::Busy => Self::Busy,
            Error::Cancelled => Self::Cancelled,
            Error::Timeout => Self::Timeout,
            Error::Download => Self::Download,
            Error::Integrity => Self::Integrity,
            Error::DiskSpace => Self::DiskSpace,
            Error::DiskFull => Self::DiskFull,
            Error::UnsafePath => Self::UnsafePath,
            Error::Io => Self::Io,
            _ => Self::State,
        }
    }
}

impl From<std::io::Error> for MeaningError {
    fn from(e: std::io::Error) -> Self {
        Error::from(e).into()
    }
}

type Result<T> = std::result::Result<T, MeaningError>;

/// Where one model stands, as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MeaningModelState {
    NotDownloaded,
    Downloading {
        #[ts(type = "number")]
        completed_bytes: u64,
        #[ts(type = "number")]
        total_bytes: u64,
    },
    /// On disk and verified, not the selected model.
    Downloaded,
    /// Selected and being loaded.
    Loading,
    /// Selected, loaded and used by every compilation.
    Ready,
    Failed {
        error: MeaningError,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, TS)]
pub struct MeaningModelStatus {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub license: String,
    #[ts(type = "number")]
    pub download_bytes: u64,
    #[ts(type = "number")]
    pub memory_bytes: u64,
    /// The files are on disk and match their manifest.
    pub downloaded: bool,
    pub state: MeaningModelState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema, TS)]
pub struct MeaningSnapshot {
    /// The model term matching uses, or `None` when it is off.
    pub selected_model_id: Option<String>,
    pub models: Vec<MeaningModelStatus>,
}

/// Renderer requests. `select` with no id turns term matching off.
#[derive(Debug, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum MeaningCommand {
    Status {},
    Download { id: String },
    Select { id: Option<String> },
    Remove { id: String },
    Cancel {},
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    name: String,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    model_id: String,
    revision: u32,
    files: Vec<ManifestFile>,
}

type Installer = Arc<dyn Fn(Option<Arc<MeaningIndex>>) + Send + Sync>;
type Observer = Arc<dyn Fn() + Send + Sync>;

enum Source {
    Download,
    /// Copies the pinned files from a local folder instead (offline tests).
    #[cfg(test)]
    Directory(PathBuf),
}

#[derive(Clone)]
enum Load {
    Off,
    Loading,
    Ready,
    Failed(MeaningError),
}

struct Progress {
    id: String,
    completed: u64,
    total: u64,
    cancel: CancellationToken,
}

struct State {
    selected: Option<String>,
    generation: u64,
    load: Load,
    download: Option<Progress>,
    /// The last download failure per model, until the next attempt or removal.
    failures: HashMap<String, MeaningError>,
}

struct Inner {
    root: PathBuf,
    catalog: Vec<MeaningProfile>,
    source: Source,
    installer: Installer,
    observer: Mutex<Option<Observer>>,
    state: Mutex<State>,
}

/// Downloads, verifies, selects and loads meaning models. Cheap to clone.
#[derive(Clone)]
pub struct MeaningService {
    inner: Arc<Inner>,
}

fn sha256(bytes: &[u8]) -> String {
    let mut h = Context::new(&SHA256);
    h.update(bytes);
    install::finish_hash(h)
}

/// Checks the installed folder against its manifest and the pinned sizes. The
/// hashes are checked again when the files are read to load.
fn validate(dir: &Path, p: &MeaningProfile) -> Result<()> {
    install::safe(dir)?;
    if !dir.is_dir() {
        return Err(MeaningError::NotDownloaded);
    }
    let mp = dir.join("manifest.json");
    install::safe(&mp)?;
    if fs::metadata(&mp)?.len() > 4096 {
        return Err(MeaningError::Integrity);
    }
    let m: Manifest =
        serde_json::from_slice(&fs::read(mp)?).map_err(|_| MeaningError::Integrity)?;
    let pinned = m.files.len() == p.files.len()
        && p.files.iter().all(|f| {
            m.files
                .iter()
                .any(|x| x.name == f.name && x.sha256 == f.sha256)
        });
    if m.schema_version != 1 || m.model_id != p.id || m.revision != p.revision || !pinned {
        return Err(MeaningError::Integrity);
    }
    for f in &p.files {
        let path = dir.join(f.name);
        install::safe(&path)?;
        if fs::metadata(path)?.len() != f.bytes {
            return Err(MeaningError::Integrity);
        }
    }
    Ok(())
}

/// Reads, hashes and loads the installed model, then embeds the vocabulary.
fn load_index(dir: &Path, p: &MeaningProfile) -> Result<MeaningIndex> {
    validate(dir, p)?;
    let read = |name: &str| -> Result<Vec<u8>> {
        let f = p
            .files
            .iter()
            .find(|f| f.name == name)
            .ok_or(MeaningError::Integrity)?;
        let path = dir.join(f.name);
        install::safe(&path)?;
        let bytes = fs::read(path)?;
        if bytes.len() as u64 != f.bytes || sha256(&bytes) != f.sha256 {
            return Err(MeaningError::Integrity);
        }
        Ok(bytes)
    };
    let tokenizer = read(TOKENIZER)?;
    let weights = read(WEIGHTS)?;
    let model = StaticModel::from_files(&tokenizer, &weights)
        .map_err(|e| MeaningError::Model(e.to_string()))?;
    MeaningIndex::new(p.id, model, p.head).map_err(|e| MeaningError::Model(e.to_string()))
}

fn global_installer() -> Installer {
    Arc::new(|index| match index {
        Some(index) => compose_meaning::install(index),
        None => compose_meaning::uninstall(),
    })
}

impl MeaningService {
    /// Opens the model folder at `root` (absolute, private). Partial downloads of
    /// models not yet installed are kept so a later download resumes.
    pub fn new(root: impl AsRef<Path>) -> Result<Self> {
        Self::with_parts(
            root.as_ref(),
            MEANING_CATALOG.to_vec(),
            Source::Download,
            global_installer(),
        )
    }

    fn with_parts(
        root: &Path,
        catalog: Vec<MeaningProfile>,
        source: Source,
        installer: Installer,
    ) -> Result<Self> {
        if !root.is_absolute() {
            return Err(MeaningError::UnsafePath);
        }
        install::private_dir(root)?;
        let pinned: Vec<&str> = catalog
            .iter()
            .filter(|p| validate(&root.join(p.id), p).is_err())
            .flat_map(|p| p.files.iter().map(|f| f.sha256))
            .collect();
        install::clear_staging(&root.join("staging"), &pinned)?;
        Ok(Self {
            inner: Arc::new(Inner {
                root: root.to_path_buf(),
                catalog,
                source,
                installer,
                observer: Mutex::new(None),
                state: Mutex::new(State {
                    selected: None,
                    generation: 0,
                    load: Load::Off,
                    download: None,
                    failures: HashMap::new(),
                }),
            }),
        })
    }

    /// Called after every status change (download progress, load finished, ...).
    pub fn observe(&self, observer: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut o) = self.inner.observer.lock() {
            *o = Some(Arc::new(observer));
        }
    }

    pub fn catalog(&self) -> &[MeaningProfile] {
        &self.inner.catalog
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>> {
        self.inner.state.lock().map_err(|_| MeaningError::State)
    }

    fn notify(&self) {
        let observer = self.inner.observer.lock().ok().and_then(|o| o.clone());
        if let Some(observer) = observer {
            observer();
        }
    }

    fn profile(&self, id: &str) -> Result<MeaningProfile> {
        self.inner
            .catalog
            .iter()
            .find(|p| p.id == id)
            .copied()
            .ok_or(MeaningError::UnknownModel)
    }

    /// The model term matching is set to use, loaded or not.
    pub fn selected(&self) -> Option<String> {
        self.lock().ok().and_then(|s| s.selected.clone())
    }

    /// `Ok` when `id` is in the catalog and its files are on disk and intact.
    pub fn require_downloaded(&self, id: &str) -> Result<()> {
        let p = self.profile(id)?;
        validate(&self.inner.root.join(p.id), &p)
    }

    pub fn snapshot(&self) -> Result<MeaningSnapshot> {
        let s = self.lock()?;
        let models = self
            .inner
            .catalog
            .iter()
            .map(|p| {
                let checked = validate(&self.inner.root.join(p.id), p);
                let downloaded = checked.is_ok();
                let selected = s.selected.as_deref() == Some(p.id);
                let state = match (&s.download, s.failures.get(p.id)) {
                    (Some(d), _) if d.id == p.id => MeaningModelState::Downloading {
                        completed_bytes: d.completed,
                        total_bytes: d.total,
                    },
                    (_, Some(error)) => MeaningModelState::Failed {
                        error: error.clone(),
                    },
                    _ if selected => match &s.load {
                        Load::Loading => MeaningModelState::Loading,
                        Load::Ready => MeaningModelState::Ready,
                        Load::Failed(error) => MeaningModelState::Failed {
                            error: error.clone(),
                        },
                        Load::Off => MeaningModelState::Downloaded,
                    },
                    _ => match checked {
                        Ok(()) => MeaningModelState::Downloaded,
                        Err(MeaningError::NotDownloaded) => MeaningModelState::NotDownloaded,
                        Err(error) => MeaningModelState::Failed { error },
                    },
                };
                MeaningModelStatus {
                    id: p.id.into(),
                    name: p.name.into(),
                    summary: p.summary.into(),
                    license: p.license.into(),
                    download_bytes: p.download_bytes(),
                    memory_bytes: p.memory_bytes,
                    downloaded,
                    state,
                }
            })
            .collect();
        Ok(MeaningSnapshot {
            selected_model_id: s.selected.clone(),
            models,
        })
    }

    /// Makes `id` the model every compilation uses, or turns term matching off
    /// with `None`. The previous index is removed at once; the new one is read,
    /// verified and embedded on its own thread and installed when ready, unless a
    /// later call replaced this choice first. A failure is kept in the status.
    pub fn activate(&self, id: Option<&str>) -> Result<()> {
        let profile = id.map(|id| self.profile(id)).transpose()?;
        let generation = {
            let mut s = self.lock()?;
            s.generation += 1;
            s.selected = profile.map(|p| p.id.to_owned());
            s.load = if profile.is_some() {
                Load::Loading
            } else {
                Load::Off
            };
            (self.inner.installer)(None);
            s.generation
        };
        let Some(p) = profile else {
            self.notify();
            return Ok(());
        };
        let dir = self.inner.root.join(p.id);
        if let Err(error) = validate(&dir, &p) {
            self.finish(generation, Err(error.clone()));
            return Err(error);
        }
        self.notify();
        let service = self.clone();
        std::thread::Builder::new()
            .name("jargon-meaning-load".into())
            .spawn(move || service.finish(generation, load_index(&dir, &p)))
            .map(|_| ())
            .map_err(|_| {
                self.finish(generation, Err(MeaningError::State));
                MeaningError::State
            })
    }

    fn finish(&self, generation: u64, result: Result<MeaningIndex>) {
        if let Ok(mut s) = self.inner.state.lock() {
            if s.generation == generation {
                match result {
                    Ok(index) => {
                        (self.inner.installer)(Some(Arc::new(index)));
                        s.load = Load::Ready;
                    }
                    Err(error) => {
                        (self.inner.installer)(None);
                        s.load = Load::Failed(error);
                    }
                }
            }
        }
        self.notify();
    }

    /// Stops a download in progress. What arrived is kept so it can resume.
    pub fn cancel_download(&self) {
        if let Ok(s) = self.inner.state.lock() {
            if let Some(d) = &s.download {
                d.cancel.cancel();
            }
        }
    }

    fn progress(&self, completed: u64) {
        let changed = self.inner.state.lock().ok().is_some_and(|mut s| {
            s.download.as_mut().is_some_and(|d| {
                let before = d.completed * 100 / d.total.max(1);
                d.completed = completed;
                completed * 100 / d.total.max(1) != before
            })
        });
        if changed {
            self.notify();
        }
    }

    /// Downloads and verifies `id` into the model folder. Only ever called for an
    /// explicit user request; one download runs at a time.
    pub async fn download(&self, id: &str) -> Result<()> {
        let p = self.profile(id)?;
        let cancel = CancellationToken::new();
        {
            let mut s = self.lock()?;
            if s.download.is_some() {
                return Err(MeaningError::Busy);
            }
            s.failures.remove(p.id);
            s.download = Some(Progress {
                id: p.id.into(),
                completed: 0,
                total: p.download_bytes(),
                cancel: cancel.clone(),
            });
        }
        self.notify();
        let result = self.fetch(&p, &cancel).await;
        if let Ok(mut s) = self.inner.state.lock() {
            s.download = None;
            if let Err(error) = &result {
                if *error != MeaningError::Cancelled {
                    s.failures.insert(p.id.into(), error.clone());
                }
            }
        }
        self.notify();
        result
    }

    async fn fetch(&self, p: &MeaningProfile, cancel: &CancellationToken) -> Result<()> {
        let root = &self.inner.root;
        let target = root.join(p.id);
        install::safe(&target)?;
        if validate(&target, p).is_ok() {
            return Ok(());
        }
        if target.exists() {
            fs::remove_dir_all(&target)?;
        }
        if fs2::available_space(root)? < p.download_bytes() + 64 * 1024 * 1024 {
            return Err(MeaningError::DiskSpace);
        }
        let staging = root.join("staging");
        install::private_dir(&staging)?;
        let mut done = 0;
        for f in &p.files {
            let part = install::partial(&staging, f.sha256);
            let base = done;
            let emit = |n: u64| self.progress(base + n);
            match &self.inner.source {
                Source::Download => install::download(f.url, &part, f.bytes, cancel, &emit).await?,
                #[cfg(test)]
                Source::Directory(dir) => {
                    install::discard(&part)?;
                    install::copy(&dir.join(f.name), &part, f.bytes, cancel, &emit).await?;
                }
            }
            install::verified(&part, f.sha256, cancel).await?;
            done += f.bytes;
        }
        check(cancel)?;
        let stage = tempfile::Builder::new()
            .prefix("install-")
            .tempdir_in(&staging)?;
        install::private_dir(stage.path())?;
        for f in &p.files {
            fs::rename(
                install::partial(&staging, f.sha256),
                stage.path().join(f.name),
            )?;
        }
        install::atomic(stage.path(), "LICENSE", LICENSE)?;
        let manifest = Manifest {
            schema_version: 1,
            model_id: p.id.into(),
            revision: p.revision,
            files: p
                .files
                .iter()
                .map(|f| ManifestFile {
                    name: f.name.into(),
                    sha256: f.sha256.into(),
                })
                .collect(),
        };
        install::atomic(
            stage.path(),
            "manifest.json",
            &serde_json::to_vec(&manifest).map_err(|_| MeaningError::State)?,
        )?;
        fs::rename(stage.path(), &target)?;
        File::open(root)?.sync_all()?;
        Ok(())
    }

    /// Deletes `id`'s files and any partial download. Removing the selected model
    /// turns term matching off first.
    pub fn remove(&self, id: &str) -> Result<()> {
        let p = self.profile(id)?;
        {
            let mut s = self.lock()?;
            if s.download.as_ref().is_some_and(|d| d.id == p.id) {
                return Err(MeaningError::Busy);
            }
            s.failures.remove(p.id);
        }
        if self.selected().as_deref() == Some(p.id) {
            self.activate(None)?;
        }
        let staging = self.inner.root.join("staging");
        for f in &p.files {
            install::discard(&install::partial(&staging, f.sha256))?;
        }
        let dir = self.inner.root.join(p.id);
        install::safe(&dir)?;
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        self.notify();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
