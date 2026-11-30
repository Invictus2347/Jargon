//! Local synthetic-only native hint qualification; no network or microphone.
use jargon_speech::{
    CancellationToken, FrozenRecognitionHints, SpeechError, SpeechService, PARAKEET_ID, WHISPER_ID,
};
use sha2::{Digest, Sha256};
use std::{
    thread,
    time::{Duration, Instant},
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if jargon_speech::is_worker_invocation() {
        return jargon_speech::run_worker().map_err(Into::into);
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("usage: hints_fixture DEDICATED_MODEL_ROOT WHISPER_BIN SYNTHETIC_WAV".into());
    }
    let bytes = std::fs::read(&args[2])?;
    let hash = format!("{:x}", Sha256::digest(&bytes));
    if hash != "80742de53d8366e5fbb42b4bdaa34d6e0367da8133cd719b2861c61bd4aa1449" {
        return Err("Use only the recorded synthetic entity fixture".into());
    }
    let s = SpeechService::new(&args[0])?;
    let token = CancellationToken::new();
    if !s
        .status()?
        .models
        .iter()
        .any(|m| m.id == WHISPER_ID && m.installed)
    {
        s.import_archive(WHISPER_ID, &args[1], &token, |_| {})?;
    }
    s.select(WHISPER_ID)?;
    s.load()?;
    let mut wav = hound::WavReader::open(&args[2])?;
    let rate = wav.spec().sample_rate;
    let audio = wav
        .samples::<i16>()
        .map(|x| x.map(|v| v as f32 / 32768.0))
        .collect::<Result<Vec<_>, _>>()?;
    let baseline = s.transcribe(&audio, rate, &token)?;
    let mut configured = vec!["Bower Hall".into(), "Parakeet".into(), "Maria Chen".into()];
    let frozen = FrozenRecognitionHints::new(WHISPER_ID, &configured)?;
    configured[0] = "Another spelling".into();
    let started = Instant::now();
    let hinted = s.transcribe_with_hints(&audio, rate, &token, &frozen)?;
    let inference_ms = started.elapsed().as_millis();
    let baseline_after_disabled = s.transcribe(&audio, rate, &token)?;
    assert_eq!(
        baseline_after_disabled, baseline,
        "native hints must not remain in the next unhinted inference"
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        s.transcribe_with_hints(&audio, rate, &cancelled, &frozen),
        Err(SpeechError::Cancelled)
    ));
    assert!(matches!(
        FrozenRecognitionHints::new(PARAKEET_ID, &["Bower Hall".into()]),
        Err(SpeechError::UnsupportedCapability(_))
    ));
    let wrong = FrozenRecognitionHints::new(PARAKEET_ID, &[])?;
    assert!(s
        .transcribe_with_hints(&audio, rate, &token, &wrong)
        .is_err());
    let active_cancel = CancellationToken::new();
    let inference_cancel = active_cancel.clone();
    let worker = s.clone();
    let samples = audio.clone();
    let hints = frozen.clone();
    let task = thread::spawn(move || {
        worker.transcribe_with_hints(&samples, rate, &inference_cancel, &hints)
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    while s
        .status()?
        .operation
        .as_ref()
        .is_none_or(|o| o.phase != "transcribing")
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(1));
    }
    let cancel_start = Instant::now();
    active_cancel.cancel();
    let joined = task.join().map_err(|_| "inference thread panicked")?;
    assert!(matches!(joined, Err(SpeechError::Cancelled)));
    let cancel_ms = cancel_start.elapsed().as_millis();
    assert!(s.status()?.loaded_model_id.is_none());
    s.unload()?;
    let model_sha256 = s
        .catalog()
        .iter()
        .find(|model| model.id == WHISPER_ID)
        .ok_or("the catalog has no Whisper model")?
        .sha256;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "fixtureSha256": hash, "model": WHISPER_ID, "modelSha256": model_sha256,
            "actualNativeHintCount": frozen.count(), "nativeInitialPrompt": "Bower Hall, Parakeet, Maria Chen",
            "baselineOriginal": baseline, "hintedOriginal": hinted, "baselineAfterHintsDisabled": baseline_after_disabled, "inferenceMs": inference_ms,
            "inFlightHintCancellation": "PASS", "cancelAndReapMs": cancel_ms,
        "preCancelledInference": "PASS", "unsupportedEngine": "PASS", "frozenEngineMismatch": "PASS",
            "scope": "actual local whisper.cpp CPU with synthetic WAV; microphone, accuracy generalization and native UI UNKNOWN"
        }))?
    );
    Ok(())
}
