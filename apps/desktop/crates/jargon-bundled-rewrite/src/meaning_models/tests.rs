//! Offline only: the files are synthetic and copied from a local folder.
use super::*;
use serde_json::json;
use std::time::{Duration, Instant};

fn canonical_temp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("jargon-meaning-test-")
        .tempdir_in("/private/tmp")
        .unwrap()
}

/// A tiny BERT-style WordPiece tokenizer and a matching F32 embedding table.
fn synthetic_files(tokenizer_ok: bool) -> (Vec<u8>, Vec<u8>) {
    let words = [
        "[PAD]", "[UNK]", "cache", "memory", "store", "fast", "slow", "##s",
    ];
    let vocab: serde_json::Map<String, serde_json::Value> = words
        .iter()
        .enumerate()
        .map(|(i, w)| ((*w).to_string(), json!(i)))
        .collect();
    let normalizer = if tokenizer_ok {
        json!({"type": "BertNormalizer", "lowercase": true})
    } else {
        json!({"type": "Lowercase"})
    };
    let tokenizer = json!({
        "normalizer": normalizer,
        "pre_tokenizer": {"type": "BertPreTokenizer"},
        "model": {
            "type": "WordPiece",
            "unk_token": "[UNK]",
            "continuing_subword_prefix": "##",
            "max_input_chars_per_word": 100,
            "vocab": vocab,
        },
    });
    let dims = 4;
    let data: Vec<u8> = (0..words.len() * dims)
        .flat_map(|i| ((i % 7) as f32 - 3.0).to_le_bytes())
        .collect();
    let header = json!({"embeddings": {
        "dtype": "F32",
        "shape": [words.len(), dims],
        "data_offsets": [0, data.len()],
    }})
    .to_string();
    let mut weights = (header.len() as u64).to_le_bytes().to_vec();
    weights.extend(header.as_bytes());
    weights.extend(data);
    (serde_json::to_vec(&tokenizer).unwrap(), weights)
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Writes the synthetic files into `source` and returns a profile pinning them
/// (or pinning a wrong hash for the weights when `wrong_hash`).
fn synthetic_profile(
    source: &Path,
    id: &'static str,
    tokenizer_ok: bool,
    wrong_hash: bool,
) -> MeaningProfile {
    let (tokenizer, weights) = synthetic_files(tokenizer_ok);
    fs::write(source.join(TOKENIZER), &tokenizer).unwrap();
    fs::write(source.join(WEIGHTS), &weights).unwrap();
    let weights_hash = if wrong_hash {
        "0".repeat(64)
    } else {
        sha256(&weights)
    };
    MeaningProfile {
        id,
        name: "Synthetic",
        summary: "Synthetic test model",
        revision: 1,
        source_revision: "synthetic",
        license: "MIT",
        memory_bytes: 1,
        files: [
            MeaningFile {
                name: WEIGHTS,
                url: "https://huggingface.co/synthetic/model.safetensors",
                bytes: weights.len() as u64,
                sha256: leak(weights_hash),
            },
            MeaningFile {
                name: TOKENIZER,
                url: "https://huggingface.co/synthetic/tokenizer.json",
                bytes: tokenizer.len() as u64,
                sha256: leak(sha256(&tokenizer)),
            },
        ],
        head: synthetic_head(&tokenizer, &weights),
    }
}

/// A classifier for the synthetic model that never adds a term: every weight
/// is zero and "no term" has the highest bias. Empty when the model will not load.
fn synthetic_head(tokenizer: &[u8], weights: &[u8]) -> &'static [u8] {
    let Ok(model) = StaticModel::from_files(tokenizer, weights) else {
        return &[];
    };
    let classes = compose_meaning::cue_names().len() + 1;
    let mut bias = vec![0.0; classes];
    bias[classes - 1] = 10.0;
    let head = compose_meaning::encode_head(
        &model,
        0.5,
        &bias,
        &vec![1.0; classes],
        &vec![0; classes * model.dims()],
    );
    Box::leak(head.into_boxed_slice())
}

type Installs = Arc<Mutex<Vec<Option<String>>>>;

/// A service over `profiles` that records what it would install instead of
/// touching the process-wide index, which other tests compile against.
fn service(
    root: &Path,
    source: &Path,
    profiles: Vec<MeaningProfile>,
) -> (MeaningService, Installs) {
    let installs: Installs = Arc::default();
    let record = installs.clone();
    let installer: Installer = Arc::new(move |index: Option<Arc<MeaningIndex>>| {
        record
            .lock()
            .unwrap()
            .push(index.map(|i| i.id().to_owned()));
    });
    let service = MeaningService::with_parts(
        root,
        profiles,
        Source::Directory(source.to_path_buf()),
        installer,
    )
    .unwrap();
    (service, installs)
}

fn state(service: &MeaningService, id: &str) -> MeaningModelStatus {
    service
        .snapshot()
        .unwrap()
        .models
        .into_iter()
        .find(|m| m.id == id)
        .unwrap()
}

fn settled(service: &MeaningService, id: &str) -> MeaningModelState {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let s = state(service, id).state;
        if s != MeaningModelState::Loading || Instant::now() > deadline {
            return s;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Each bundled classifier must be trained for its model's table (rows by
/// dims) and on the current vocabulary. When this fails after a vocabulary
/// edit, retrain with `eval/jargon/meaning/train_head.py`.
#[test]
fn bundled_classifiers_match_their_models_and_the_vocabulary() {
    for (p, rows, dims) in [
        (&MEANING_CATALOG[0], 29_528, 256),
        (&MEANING_CATALOG[1], 63_091, 512),
    ] {
        compose_meaning::check_head(p.head, rows, dims).unwrap_or_else(|e| panic!("{}: {e}", p.id));
    }
    assert!(compose_meaning::check_head(MEANING_CATALOG[0].head, 63_091, 512).is_err());
}

#[test]
fn catalog_pins_two_mit_models_by_revision_size_and_hash() {
    assert_eq!(MEANING_CATALOG.len(), 2);
    assert_eq!(MEANING_CATALOG[0].id, MEANING_SMALL_ID);
    assert_eq!(MEANING_CATALOG[1].id, MEANING_LARGE_ID);
    assert_eq!(MEANING_CATALOG[0].download_bytes(), 30_236_760 + 683_666);
    assert_eq!(MEANING_CATALOG[1].download_bytes(), 129_210_456 + 1_493_150);
    for p in &MEANING_CATALOG {
        assert_eq!(p.license, "MIT");
        assert_eq!(p.source_revision.len(), 40);
        let mut names: Vec<_> = p.files.iter().map(|f| f.name).collect();
        names.sort_unstable();
        assert_eq!(names, [WEIGHTS, TOKENIZER]);
        for f in &p.files {
            assert!(f
                .url
                .starts_with("https://huggingface.co/minishlab/potion-base-"));
            assert!(f
                .url
                .ends_with(&format!("/resolve/{}/{}", p.source_revision, f.name)));
            assert!(install::allowed(&reqwest::Url::parse(f.url).unwrap()));
            assert_eq!(f.sha256.len(), 64);
            assert!(f
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
            assert!(f.bytes > 0);
        }
    }
    let d = canonical_temp();
    let real = MeaningService::new(d.path()).unwrap();
    assert_eq!(real.catalog().len(), 2);
    let snapshot = real.snapshot().unwrap();
    assert_eq!(snapshot.selected_model_id, None);
    assert!(snapshot
        .models
        .iter()
        .all(|m| m.state == MeaningModelState::NotDownloaded && !m.downloaded));
    assert!(MeaningService::new("relative/meaning").is_err());
}

#[tokio::test]
async fn download_verifies_keeps_the_license_and_loads_off_thread() {
    let (root, source) = (canonical_temp(), canonical_temp());
    let p = synthetic_profile(source.path(), "synthetic-good", true, false);
    let (service, installs) = service(root.path(), source.path(), vec![p]);
    assert_eq!(
        service.activate(Some(p.id)),
        Err(MeaningError::NotDownloaded)
    );
    assert_eq!(
        state(&service, p.id).state,
        MeaningModelState::Failed {
            error: MeaningError::NotDownloaded
        }
    );
    service.activate(None).unwrap();
    service.download(p.id).await.unwrap();
    let dir = root.path().join(p.id);
    assert_eq!(fs::read(dir.join("LICENSE")).unwrap(), LICENSE);
    assert!(dir.join("manifest.json").is_file());
    let status = state(&service, p.id);
    assert!(status.downloaded);
    assert_eq!(status.state, MeaningModelState::Downloaded);
    assert_eq!(status.download_bytes, p.download_bytes());

    service.activate(Some(p.id)).unwrap();
    assert_eq!(settled(&service, p.id), MeaningModelState::Ready);
    assert_eq!(service.selected().as_deref(), Some(p.id));
    assert_eq!(
        installs
            .lock()
            .unwrap()
            .last()
            .cloned()
            .flatten()
            .as_deref(),
        Some(p.id)
    );

    service.activate(None).unwrap();
    assert_eq!(installs.lock().unwrap().last(), Some(&None));
    assert_eq!(service.snapshot().unwrap().selected_model_id, None);
    assert_eq!(state(&service, p.id).state, MeaningModelState::Downloaded);
}

#[tokio::test]
async fn a_file_that_fails_its_hash_is_refused_and_nothing_is_installed() {
    let (root, source) = (canonical_temp(), canonical_temp());
    let p = synthetic_profile(source.path(), "synthetic-bad-hash", true, true);
    let (service, installs) = service(root.path(), source.path(), vec![p]);
    assert_eq!(service.download(p.id).await, Err(MeaningError::Integrity));
    assert!(!root.path().join(p.id).exists());
    assert!(!install::partial(&root.path().join("staging"), p.files[0].sha256).exists());
    let status = state(&service, p.id);
    assert!(!status.downloaded);
    assert_eq!(
        status.state,
        MeaningModelState::Failed {
            error: MeaningError::Integrity
        }
    );
    assert!(installs.lock().unwrap().iter().all(Option::is_none));
}

#[tokio::test]
async fn a_model_that_will_not_load_is_reported_and_left_uninstalled() {
    let (root, source) = (canonical_temp(), canonical_temp());
    let p = synthetic_profile(source.path(), "synthetic-bad-tokenizer", false, false);
    let (service, installs) = service(root.path(), source.path(), vec![p]);
    service.download(p.id).await.unwrap();
    service.activate(Some(p.id)).unwrap();
    match settled(&service, p.id) {
        MeaningModelState::Failed {
            error: MeaningError::Model(why),
        } => assert!(why.contains("normalizer"), "{why}"),
        other => panic!("expected a load failure, got {other:?}"),
    }
    assert!(installs.lock().unwrap().iter().all(Option::is_none));
}

#[tokio::test]
async fn damaged_files_are_caught_before_loading() {
    let (root, source) = (canonical_temp(), canonical_temp());
    let p = synthetic_profile(source.path(), "synthetic-damaged", true, false);
    let (service, _installs) = service(root.path(), source.path(), vec![p]);
    service.download(p.id).await.unwrap();
    let weights = root.path().join(p.id).join(WEIGHTS);
    let mut bytes = fs::read(&weights).unwrap();
    // Same size, different content: only the hash check at load time sees it.
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&weights, &bytes).unwrap();
    service.activate(Some(p.id)).unwrap();
    assert_eq!(
        settled(&service, p.id),
        MeaningModelState::Failed {
            error: MeaningError::Integrity
        }
    );
    // A truncated file is caught by the size check alone.
    fs::write(&weights, b"short").unwrap();
    assert_eq!(
        service.require_downloaded(p.id),
        Err(MeaningError::Integrity)
    );
    service.activate(None).unwrap();
    assert!(!state(&service, p.id).downloaded);
}

#[tokio::test]
async fn removing_the_selected_model_turns_term_matching_off() {
    let (root, source) = (canonical_temp(), canonical_temp());
    let p = synthetic_profile(source.path(), "synthetic-remove", true, false);
    let (service, installs) = service(root.path(), source.path(), vec![p]);
    service.download(p.id).await.unwrap();
    service.activate(Some(p.id)).unwrap();
    assert_eq!(settled(&service, p.id), MeaningModelState::Ready);
    service.remove(p.id).unwrap();
    assert_eq!(service.selected(), None);
    assert_eq!(installs.lock().unwrap().last(), Some(&None));
    assert!(!root.path().join(p.id).exists());
    assert_eq!(
        state(&service, p.id).state,
        MeaningModelState::NotDownloaded
    );
    assert_eq!(
        service.remove("not-in-catalog"),
        Err(MeaningError::UnknownModel)
    );
    assert_eq!(
        service.activate(Some("not-in-catalog")),
        Err(MeaningError::UnknownModel)
    );
}

#[tokio::test]
async fn a_later_choice_wins_over_a_load_still_running() {
    let (root, source) = (canonical_temp(), canonical_temp());
    let p = synthetic_profile(source.path(), "synthetic-race", true, false);
    let (service, installs) = service(root.path(), source.path(), vec![p]);
    service.download(p.id).await.unwrap();
    service.activate(Some(p.id)).unwrap();
    service.activate(None).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(service.selected(), None);
    assert_eq!(installs.lock().unwrap().last(), Some(&None));
    assert_eq!(state(&service, p.id).state, MeaningModelState::Downloaded);
}

#[test]
fn errors_serialize_as_typed_codes() {
    assert_eq!(
        serde_json::to_value(MeaningModelState::Failed {
            error: MeaningError::Model("bad".into())
        })
        .unwrap(),
        json!({"state": "failed", "error": {"code": "model", "detail": "bad"}})
    );
    assert_eq!(
        serde_json::to_value(MeaningModelState::Downloading {
            completed_bytes: 1,
            total_bytes: 2
        })
        .unwrap(),
        json!({"state": "downloading", "completed_bytes": 1, "total_bytes": 2})
    );
    let command: MeaningCommand = serde_json::from_str(r#"{"kind":"select","id":null}"#).unwrap();
    assert!(matches!(command, MeaningCommand::Select { id: None }));
}
