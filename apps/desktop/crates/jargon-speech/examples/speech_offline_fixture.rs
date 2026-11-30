//! Usage: speech_offline_fixture MODEL_ROOT ARCHIVE WAV (synthetic fixture only).
//! The import is local. Run again with --installed instead of ARCHIVE to prove
//! the inference route needs no installer/network client.
use jargon_speech::{CancellationToken, SpeechError, SpeechService, PARAKEET_ID};
use std::{path::PathBuf, time::Instant};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if jargon_speech::is_worker_invocation() {
        return jargon_speech::run_worker().map_err(Into::into);
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 && args.len() != 4 {
        return Err(
            "usage: speech_offline_fixture MODEL_ROOT ARCHIVE|--installed|--download WAV [MODEL_ID]"
                .into(),
        );
    }
    let model_id = args.get(3).map(String::as_str).unwrap_or(PARAKEET_ID);
    let service = SpeechService::new(PathBuf::from(&args[0]))?;
    let cancel = CancellationToken::new();
    if args[1] != "--installed"
        && !service
            .status()?
            .models
            .iter()
            .find(|m| m.id == model_id)
            .ok_or("unknown model")?
            .installed
    {
        let progress = |p: jargon_speech::InstallProgress| {
            if p.completed_bytes == p.total_bytes {
                eprintln!("{:?}: {} bytes", p.phase, p.completed_bytes);
            }
        };
        if args[1] == "--download" {
            service.install_download(model_id, &cancel, progress)?;
        } else {
            service.import_archive(model_id, &args[1], &cancel, progress)?;
        }
    }
    service.select(model_id)?;
    let begin = Instant::now();
    service.load()?;
    let load_ms = begin.elapsed().as_millis();
    assert!(matches!(
        service.remove(model_id),
        Err(SpeechError::ModelInUse)
    ));
    let mut reader = hound::WavReader::open(&args[2])?;
    let spec = reader.spec();
    if spec.channels != 1
        || spec.sample_format != hound::SampleFormat::Int
        || spec.bits_per_sample != 16
    {
        return Err("fixture must be 16-bit mono WAV".into());
    }
    let samples = reader
        .samples::<i16>()
        .map(|x| x.map(|s| s as f32 / 32768.0))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let begin = Instant::now();
    let text = service.transcribe(&samples, spec.sample_rate, &cancel)?;
    let inference_ms = begin.elapsed().as_millis();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert!(matches!(
        service.transcribe(&samples, spec.sample_rate, &cancelled),
        Err(SpeechError::Cancelled)
    ));
    service.unload()?;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"model":model_id,"runtime":"transcribe-rs 0.3.8","sampleRate":spec.sample_rate,"samples":samples.len(),"loadMs":load_ms,"inferenceMs":inference_ms,"text":text,"leaseRemoval":"PASS","preCancelledInference":"PASS","unload":"PASS","networkInference":"none in adapter"})
        )?
    );
    Ok(())
}
