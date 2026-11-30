//! Explicit real-artifact qualification: ignored in ordinary unit suites.
//! JARGON_SPEECH_ARCHIVE=/path/to/parakeet-v3-int8.tar.gz
//! JARGON_SPEECH_FIXTURE=/path/to/synthetic.wav cargo test --release -- --ignored
use jargon_speech::{CancellationToken, InstallPhase, SpeechError, SpeechService, PARAKEET_ID};

#[test]
#[ignore = "downloads the pinned 478 MB catalog artifact"]
fn real_catalog_download_installs_verified_model() {
    let root = tempfile::tempdir().unwrap();
    let service = SpeechService::new(root.path()).unwrap();
    service
        .install_download(PARAKEET_ID, &CancellationToken::new(), |_| {})
        .unwrap();
    service.select(PARAKEET_ID).unwrap();
    assert_eq!(
        service.status().unwrap().selected_model_id.as_deref(),
        Some(PARAKEET_ID)
    );
}
use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires separately downloaded pinned model archive and synthetic WAV"]
fn real_artifact_lifecycle_corruption_and_cancellation() {
    let archive = std::env::var("JARGON_SPEECH_ARCHIVE").expect("set archive path");
    let fixture = std::env::var("JARGON_SPEECH_FIXTURE").expect("set synthetic fixture path");
    let root = tempfile::tempdir().unwrap();
    let s = SpeechService::with_worker_executable(
        root.path(),
        env!("CARGO_BIN_EXE_jargon-speech-worker"),
    )
    .unwrap();
    let c = CancellationToken::new();
    let result = s.import_archive(PARAKEET_ID, &archive, &c, |p| {
        if matches!(p.phase, InstallPhase::Copying) && p.completed_bytes > 0 {
            c.cancel();
        }
    });
    assert!(matches!(result, Err(SpeechError::Cancelled)));
    assert!(!s.status().unwrap().models[0].installed);
    assert_eq!(
        fs::read_dir(root.path().join("staging")).unwrap().count(),
        0
    );
    let c = CancellationToken::new();
    s.import_archive(PARAKEET_ID, &archive, &c, |_| {}).unwrap();
    assert!(s.status().unwrap().selected_model_id.is_none());
    s.select(PARAKEET_ID).unwrap();
    s.load().unwrap();
    assert!(matches!(
        s.remove(PARAKEET_ID),
        Err(SpeechError::ModelInUse)
    ));
    let mut wav = hound::WavReader::open(fixture).unwrap();
    let rate = wav.spec().sample_rate;
    let audio = wav
        .samples::<i16>()
        .map(|s| s.unwrap() as f32 / 32768.0)
        .collect::<Vec<_>>();
    let cancel = CancellationToken::new();
    let worker_s = s.clone();
    let worker_audio = audio.clone();
    let worker_cancel = cancel.clone();
    let task = thread::spawn(move || worker_s.transcribe(&worker_audio, rate, &worker_cancel));
    let deadline = Instant::now() + Duration::from_secs(10);
    while s
        .status()
        .unwrap()
        .operation
        .as_ref()
        .is_none_or(|o| o.phase != "transcribing")
    {
        assert!(Instant::now() < deadline, "transcription never started");
        thread::yield_now();
    }
    cancel.cancel();
    assert!(matches!(task.join().unwrap(), Err(SpeechError::Cancelled)));
    assert!(s.status().unwrap().loaded_model_id.is_none());
    assert!(s.status().unwrap().operation.is_none());
    s.load().unwrap();
    let text = s
        .transcribe(&audio, rate, &CancellationToken::new())
        .unwrap();
    assert!(
        text.contains("main heading larger") && text.contains("professional reply"),
        "{text}"
    );
    // Real 48kHz input exercises the adapter's native-rate contract.
    let native: Vec<f32> = audio.iter().flat_map(|s| [*s; 3]).collect();
    let resampled_text = s
        .transcribe(&native, 48000, &CancellationToken::new())
        .unwrap();
    assert!(
        resampled_text.contains("main heading larger"),
        "{resampled_text}"
    );
    s.unload().unwrap();
    drop(s);
    let s = SpeechService::with_worker_executable(
        root.path(),
        env!("CARGO_BIN_EXE_jargon-speech-worker"),
    )
    .unwrap();
    assert_eq!(
        s.status().unwrap().selected_model_id.as_deref(),
        Some(PARAKEET_ID)
    );
    // Same-size modification is detected by the load-time full SHA check.
    let model = root.path().join(PARAKEET_ID).join("vocab.txt");
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(model)
        .unwrap();
    let mut byte = [0u8];
    f.read_exact(&mut byte).unwrap();
    byte[0] ^= 1;
    f.seek(SeekFrom::Start(0)).unwrap();
    f.write_all(&byte).unwrap();
    drop(f);
    assert!(matches!(s.load(), Err(SpeechError::HashMismatch(_))));
    assert!(s.status().unwrap().loaded_model_id.is_none());
    s.remove(PARAKEET_ID).unwrap();
    assert!(!s.status().unwrap().models[0].installed);
    assert!(s.status().unwrap().selected_model_id.is_none());
    // A full-size corrupt source must fail before model-directory activation.
    let bad = root.path().join("corrupt.tar.gz");
    fs::copy(&archive, &bad).unwrap();
    let mut f = OpenOptions::new().write(true).open(&bad).unwrap();
    f.write_all(b"NOTGZIP!").unwrap();
    drop(f);
    assert!(matches!(
        s.import_archive(PARAKEET_ID, bad, &CancellationToken::new(), |_| {}),
        Err(SpeechError::HashMismatch(_))
    ));
    assert!(!s.status().unwrap().models[0].installed);
    assert!(s.status().unwrap().selected_model_id.is_none());
}
