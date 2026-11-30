//! Uses only explicit local fixtures. No network call is part of this test.
use jargon_speech::{CancellationToken, SpeechError, SpeechService, PARAKEET_ID, WHISPER_ID};
use std::{
    thread,
    time::{Duration, Instant},
};
#[test]
#[ignore = "requires separately installed verified Whisper file, Parakeet archive, and synthetic WAV"]
fn paired_engines_switch_without_mixed_results_or_fallback() {
    let parakeet = std::env::var("JARGON_SPEECH_ARCHIVE").unwrap();
    let whisper = std::env::var("JARGON_WHISPER_MODEL").unwrap();
    let fixture = std::env::var("JARGON_SPEECH_FIXTURE").unwrap();
    let root = tempfile::tempdir().unwrap();
    let make = || {
        SpeechService::with_worker_executable(
            root.path(),
            env!("CARGO_BIN_EXE_jargon-speech-worker"),
        )
        .unwrap()
    };
    let s = make();
    let token = CancellationToken::new();
    s.import_archive(PARAKEET_ID, &parakeet, &token, |_| {})
        .unwrap();
    s.import_archive(WHISPER_ID, &whisper, &token, |_| {})
        .unwrap();
    let mut wav = hound::WavReader::open(fixture).unwrap();
    let rate = wav.spec().sample_rate;
    let audio = wav
        .samples::<i16>()
        .map(|x| x.unwrap() as f32 / 32768.0)
        .collect::<Vec<_>>();
    s.select(WHISPER_ID).unwrap();
    s.load().unwrap();
    let cancel = CancellationToken::new();
    let worker = s.clone();
    let worker_cancel = cancel.clone();
    let samples = audio.clone();
    let task = thread::spawn(move || worker.transcribe(&samples, rate, &worker_cancel));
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
    assert!(matches!(s.select(PARAKEET_ID), Err(SpeechError::Busy)));
    assert!(matches!(s.unload(), Err(SpeechError::Busy)));
    cancel.cancel();
    assert!(matches!(task.join().unwrap(), Err(SpeechError::Cancelled)));
    assert!(s.status().unwrap().loaded_model_id.is_none());
    for id in [PARAKEET_ID, WHISPER_ID] {
        s.select(id).unwrap();
        s.load().unwrap();
        let text = s.transcribe(&audio, rate, &token).unwrap();
        assert!(text.contains("main heading larger"), "{id}: {text}");
        assert_eq!(s.status().unwrap().selected_model_id.as_deref(), Some(id));
        assert_eq!(s.status().unwrap().loaded_model_id.as_deref(), Some(id));
        assert!(matches!(s.remove(id), Err(SpeechError::ModelInUse)));
        assert_eq!(
            s.validate_initial_prompt(id, Some("Bower Hall")).is_ok(),
            id == WHISPER_ID
        );
    }
    s.unload().unwrap();
    drop(s);
    let s = make();
    assert_eq!(
        s.status().unwrap().selected_model_id.as_deref(),
        Some(WHISPER_ID)
    );
    s.remove(WHISPER_ID).unwrap();
    assert!(s.status().unwrap().selected_model_id.is_none());
    assert!(matches!(
        s.select(WHISPER_ID),
        Err(SpeechError::NotInstalled(_))
    ));
    assert!(matches!(
        s.select("unavailable-engine"),
        Err(SpeechError::UnknownModel(_))
    ));
    assert!(matches!(s.load(), Err(SpeechError::NoSelection)));
    s.select(PARAKEET_ID).unwrap();
    assert_eq!(
        s.status().unwrap().selected_model_id.as_deref(),
        Some(PARAKEET_ID)
    );
}
