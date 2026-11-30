# jargon-capture

Native microphone capture. CPAL owns the input stream on one dedicated worker thread, and an rtrb single-producer ring carries mono samples out of the audio callback. The callback does not lock, allocate, log, block or send UI events. PCM never leaves native code.

## Entry points

`Recorder::new()` and `list_devices()` never open a stream. Call `start`, `stop` and `cancel` from a blocking executor and check the session generation before and after each call. One recorder runs one capture at a time.

- `start(Option<String>) -> Result<CaptureInfo, CaptureError>` opens the given device or the current system default. It succeeds only after a callback delivers a complete audio frame (silence counts); CPAL setup alone never does. The first frame must arrive within five seconds of playback.
- `stop() -> Result<AudioBuffer, CaptureError>` waits up to 300 ms for one more callback, releases the stream and returns the audio. The device rate is kept in `sample_rate`; channels are averaged to mono and non-finite samples sanitized. Resampling belongs to speech recognition.
- `cancel()` fences the callback immediately, then asks the worker to clean up. Pending requests get `Cancelled`, the audio is discarded, and a late callback cannot reach a later recording. Repeating it is safe.
- `snapshot()` reports status, RMS level, peak, clipping, duration and a meter sequence without affecting the recording. Meters publish at most 29.5 Hz and vanish after 200 ms without new data. `last_error()` returns the typed failure.
- `list_devices()` returns stable native IDs (CoreAudio UIDs on macOS); `is_default` compares IDs, so identically named microphones stay distinct. Name-based tokens are rejected. A missing selected device is `DeviceNotFound`; there is no silent fallback or mid-session switch.

Capture is bounded to 120 seconds, 8 to 192 kHz and 1 to 32 channels, with storage allocated before playback (about 94 MB at 192 kHz). Hitting the limit releases the stream and keeps the bounded recording for `stop`. An overrun, a transport failure or two seconds without callbacks fails the recording; a silent microphone still delivers callbacks.

Driver calls may block. Start and enumeration return a typed timeout after ten seconds, and stop and cancel have bounded acknowledgements. A timeout fences future callbacks and reports failure without claiming the stream was released; if the OS call never returns, the worker is detached so shutdown does not hang. The app owns permission prompts, usage descriptions, shortcuts, sleep and quit cancellation and the session fence.

## Testing

`cargo test --locked -p jargon-capture` from `apps/desktop` uses synthetic callbacks and an injected stream opener; it never enumerates or opens a microphone. Real device behaviour needs a manual run in the app.

## Provenance

The command worker, typed CPAL callback, ring transport and stop-boundary acknowledgement are adapted from `src-tauri/src/audio_toolkit/audio/recorder.rs` in [cjpais/Handy](https://github.com/cjpais/Handy/tree/ba10ce1943ef34e93c09494027fc0b9ced2e8a44) at revision `ba10ce1943ef34e93c09494027fc0b9ced2e8a44`. Handy's VAD, resampling, model handling, visualisation, device caching, logging and settings are not used. `Handy-MIT.txt` keeps the MIT notice. CPAL is Apache-2.0; rtrb is MIT OR Apache-2.0.
