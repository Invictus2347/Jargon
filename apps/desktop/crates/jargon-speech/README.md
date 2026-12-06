# jargon-speech

Local speech recognition. Model work runs in a child process; the host must call `run_worker()` when `is_worker_invocation()` is true, before starting Tauri.

```rust,ignore
let service = SpeechService::new(app_data.join("speech-models"))?;
let token = CancellationToken::new();
service.install_download(PARAKEET_ID, &token, emit_progress)?; // or import_archive(...)
service.select(PARAKEET_ID)?;
service.load_with_cancel(&token)?;
let original = service.transcribe(&mono_native_pcm, native_sample_rate, &token)?;
service.unload()?;
```

`SpeechService` and `CancellationToken` are `Clone + Send + Sync`; keep one service per model root and clone it. Calls block, so run them on worker threads. One operation runs at a time (`busy` otherwise); `status()` and cancellation are always available. `SpeechError::code()` gives stable error identifiers.

The caller owns microphone permission, capture, downmixing and what happens to the transcript. The crate validates samples and converts 8–192 kHz mono PCM to 16 kHz. Recognizer text is returned unmodified: no trimming, cleanup, mapping or remote fallback. Recognition hints (`transcribe_with_hints`) pass a bounded spelling prompt to models that accept one and are rejected for the rest.

## Models

The catalog pins Parakeet V3 (ONNX INT8) and Whisper Small, Medium, Large Turbo and Large (GGML), each by URL, size and SHA-256. The compile-time catalog is the only source of trust; nothing remote can change it. Whisper runs on the CPU backend because Metal allocation crashes inside the restricted worker.

## Limits

- Input: at most 120 seconds of audio.
- Load: 60 seconds, including file verification.
- Recognition: `clamp(2 * audio_seconds + 5, 10, 60)` seconds, including resampling and IPC.
- Worker pipe frames: 7,680,000 PCM bytes, 4,096 path bytes, 65,536 output bytes. Audio is never written to disk.
- Download: 15-second connect timeout, 15-minute request limit, from this repository's `models-v1` GitHub release, with redirects only to the https hosts allowlisted in `install.rs` (`github.com` release downloads for this repository, and `release-assets.githubusercontent.com`).

Cancellation kills the worker within 10 ms. A crash or an expired deadline returns `worker_crashed` or `timeout`, and the next load starts a fresh worker. The worker exits if its parent goes away.

## Integrity

Installation checks free space (archive, extracted files and 128 MiB headroom), extracts into private staging, checks the archive's size and hash and every extracted file, rejects links, path traversal, special files, duplicates and unknown files, then activates with a rename. An installed model is never replaced implicitly, and installing never selects a model. Offline import accepts only the exact pinned artifact. `select` and `load` rehash every file; `status.models[].verified` reports the stored receipt, not a fresh scan. A removed model that is loaded returns `model_in_use`.

A download keeps what has arrived in `staging/<sha256>.part` and continues with a `Range` request after a cancel, a dropped connection or a restart; a server that answers 200 instead of 206 restarts the file. A file that fails its hash is deleted. At startup, a `.part` file more than seven days old, or whose model is already installed, is removed.

The model root holds `service.lock`, `selection.json`, `staging/` and one directory per installed model with its `manifest.json`. No audio, transcript or key is stored. Unreadable selection metadata leaves the service usable with no selection and a `selectionError` status; files are kept.

## Testing

From `apps/desktop`, `cargo test --locked -p jargon-speech` runs the synthetic and fake-worker tests. Building the Whisper backend needs CMake and a C/C++ toolchain. Tests against real model files are ignored by default because weights are not committed:

```sh
JARGON_SPEECH_ARCHIVE=/absolute/path/parakeet-v3-int8.tar.gz \
JARGON_SPEECH_FIXTURE=/absolute/path/synthetic.wav \
cargo test --release --locked -p jargon-speech -- --include-ignored
```

`tests/model_switch.rs` also needs `JARGON_WHISPER_MODEL=/absolute/path/ggml-small.bin`. The `speech_offline_fixture` example takes `MODEL_ROOT ARTIFACT|--download|--installed WAV [MODEL_ID]`, and `hints_fixture` takes `MODEL_ROOT WHISPER_BIN WAV`. Both print recognizer text, so use synthetic WAV files only. Model and runtime attribution is in `THIRD-PARTY-NOTICES.md`.
