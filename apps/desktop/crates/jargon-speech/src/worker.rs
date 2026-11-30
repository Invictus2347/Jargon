//! Private bounded protocol over inherited pipes. Workers have no installer,
//! storage lock, network client, UI or capture authority.
use crate::{CancellationToken, FrozenRecognitionHints, Result, SpeechError};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use transcribe_rs::onnx::{
    parakeet::{ParakeetModel, ParakeetParams},
    Quantization,
};
use transcribe_rs::whisper_cpp::{WhisperEngine, WhisperInferenceParams, WhisperLoadParams};

#[derive(Serialize, Deserialize)]
struct LoadRequest {
    schema_version: u32,
    model_id: String,
    directory: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InferenceOptions {
    model_id: String,
    initial_prompt: Option<String>,
}
const MAX_OPTIONS_BYTES: usize = 512;
fn encode_inference(audio: &[f32], hints: &FrozenRecognitionHints) -> Result<Vec<u8>> {
    let options = serde_json::to_vec(&InferenceOptions {
        model_id: hints.model_id().into(),
        initial_prompt: hints.prompt().map(str::to_owned),
    })
    .map_err(|_| protocol("Invalid inference options"))?;
    if options.len() > MAX_OPTIONS_BYTES {
        return Err(protocol("Oversized inference options"));
    }
    let mut body = Vec::with_capacity(4 + options.len() + audio.len() * 4);
    body.extend_from_slice(&(options.len() as u32).to_le_bytes());
    body.extend_from_slice(&options);
    for value in audio {
        body.extend_from_slice(&value.to_le_bytes());
    }
    Ok(body)
}
fn decode_inference(body: &[u8], loaded_id: &str) -> Result<(Vec<f32>, Option<String>)> {
    let header = body
        .first_chunk::<4>()
        .ok_or_else(|| protocol("Truncated inference options"))?;
    let size = u32::from_le_bytes(*header) as usize;
    if size > MAX_OPTIONS_BYTES {
        return Err(protocol("Oversized inference options"));
    }
    let options = body
        .get(4..4 + size)
        .ok_or_else(|| protocol("Truncated inference options"))?;
    let options: InferenceOptions =
        serde_json::from_slice(options).map_err(|_| protocol("Invalid inference options"))?;
    if options.model_id != loaded_id {
        return Err(protocol("Inference engine changed"));
    }
    crate::hints::validate_prompt(loaded_id, options.initial_prompt.as_deref())?;
    let pcm = &body[4 + size..];
    if pcm.is_empty() || pcm.len() > MAX_AUDIO_BYTES || !pcm.len().is_multiple_of(4) {
        return Err(SpeechError::InvalidAudio);
    }
    let audio = pcm
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect::<Vec<_>>();
    if audio.iter().any(|x| !x.is_finite()) {
        return Err(SpeechError::InvalidAudio);
    }
    Ok((audio, options.initial_prompt))
}
enum LoadedModel {
    Parakeet(ParakeetModel),
    Whisper(WhisperEngine),
}

const WORKER_FLAG: &str = "--jargon-speech-worker";
const MAX_AUDIO_BYTES: usize = 16000 * 120 * 4;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_PATH_BYTES: usize = 4096;
const DEADLINE: Duration = Duration::from_secs(60);

pub fn is_worker_invocation() -> bool {
    std::env::args_os().nth(1).is_some_and(|a| a == WORKER_FLAG)
}
fn protocol(message: &str) -> SpeechError {
    SpeechError::WorkerCrashed(message.into())
}
fn write_frame(out: &mut impl Write, kind: u8, body: &[u8]) -> Result<()> {
    let count = u32::try_from(body.len()).map_err(|_| protocol("Oversized worker frame"))?;
    out.write_all(&[kind])?;
    out.write_all(&count.to_le_bytes())?;
    out.write_all(body)?;
    out.flush()?;
    Ok(())
}
fn read_frame(input: &mut impl Read, max: usize) -> Result<(u8, Vec<u8>)> {
    let mut header = [0; 5];
    input
        .read_exact(&mut header)
        .map_err(|_| protocol("Speech worker closed its pipe"))?;
    let [_, size @ ..] = header;
    let size = u32::from_le_bytes(size) as usize;
    if size > max {
        return Err(protocol("Oversized worker response"));
    }
    let mut body = vec![0; size];
    input
        .read_exact(&mut body)
        .map_err(|_| protocol("Truncated worker response"))?;
    Ok((header[0], body))
}
fn stop_child(child: &Arc<Mutex<Child>>) {
    if let Ok(mut c) = child.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
}
struct Watchdog {
    /// Signalling or dropping this wakes the watchdog thread at once, so `finish` never waits
    /// out a poll interval.
    stop: Option<mpsc::Sender<()>>,
    reason: Arc<AtomicU8>,
    thread: Option<JoinHandle<()>>,
}
impl Watchdog {
    fn new(child: Arc<Mutex<Child>>, cancel: CancellationToken, budget: Duration) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let reason = Arc::new(AtomicU8::new(0));
        let why = reason.clone();
        let deadline = Instant::now() + budget;
        let thread = thread::spawn(move || loop {
            let code = if cancel.is_cancelled() {
                1
            } else if Instant::now() >= deadline {
                2
            } else {
                0
            };
            if code != 0 {
                why.store(code, Ordering::Release);
                stop_child(&child);
                break;
            }
            // A stop (or a dropped sender) ends the wait immediately; otherwise poll every 10 ms.
            match stopped.recv_timeout(Duration::from_millis(10)) {
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                _ => break,
            }
        });
        Self {
            stop: Some(stop),
            reason,
            thread: Some(thread),
        }
    }
    fn finish(mut self) -> u8 {
        self.halt();
        self.reason.load(Ordering::Acquire)
    }
    fn halt(&mut self) {
        // Dropping the sender wakes the watchdog thread at once.
        self.stop = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
impl Drop for Watchdog {
    fn drop(&mut self) {
        self.halt();
    }
}

pub(crate) struct EngineWorker {
    child: Arc<Mutex<Child>>,
    stdin: ChildStdin,
    responses: Receiver<Result<(u8, Vec<u8>)>>,
    reader: Option<JoinHandle<()>>,
}
impl Drop for EngineWorker {
    fn drop(&mut self) {
        stop_child(&self.child);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}
impl EngineWorker {
    pub(crate) fn is_running(&self) -> bool {
        self.child
            .lock()
            .ok()
            .and_then(|mut c| c.try_wait().ok())
            .is_some_and(|exit| exit.is_none())
    }
    fn spawn(executable: &Path) -> Result<Self> {
        let mut child = Command::new(executable)
            .arg(WORKER_FLAG)
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                SpeechError::WorkerCrashed(format!("Could not start local speech worker: {e}"))
            })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| protocol("No worker input pipe"))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| protocol("No worker output pipe"))?;
        let (sender, responses) = mpsc::sync_channel(1);
        let reader = thread::spawn(move || loop {
            let response = read_frame(&mut stdout, MAX_TEXT_BYTES);
            let failed = response.is_err();
            if sender.try_send(response).is_err() || failed {
                break;
            }
        });
        Ok(Self {
            child: Arc::new(Mutex::new(child)),
            stdin,
            responses,
            reader: Some(reader),
        })
    }
    fn request(
        &mut self,
        kind: u8,
        body: &[u8],
        cancel: &CancellationToken,
        budget: Duration,
    ) -> Result<(u8, Vec<u8>)> {
        cancel.check()?;
        // The independent watchdog covers BOTH a blocked pipe write and a
        // blocked read, and kills/reaps the native process on cancel/deadline.
        let watchdog = Watchdog::new(self.child.clone(), cancel.clone(), budget);
        let result = write_frame(&mut self.stdin, kind, body).and_then(|_| {
            self.responses
                .recv_timeout(budget + Duration::from_secs(1))
                .map_err(|_| protocol("Speech worker stopped responding"))?
        });
        let reason = watchdog.finish();
        if reason != 0 || cancel.is_cancelled() {
            stop_child(&self.child);
            return Err(if reason == 2 {
                SpeechError::Timeout
            } else {
                SpeechError::Cancelled
            });
        }
        let (kind, body) = result.map_err(|e| protocol(&e.to_string()))?;
        if kind == 3 {
            let message =
                String::from_utf8(body).map_err(|_| protocol("Invalid worker error encoding"))?;
            return Err(crate::runtime_error(message));
        }
        Ok((kind, body))
    }
    pub(crate) fn load(
        executable: &Path,
        model: &Path,
        model_id: &str,
        cancel: &CancellationToken,
        budget: Duration,
    ) -> Result<Self> {
        cancel.check()?;
        let model = model
            .to_str()
            .ok_or_else(|| protocol("Model path is not UTF-8"))?;
        if model.len() > MAX_PATH_BYTES {
            return Err(protocol("Model path exceeds worker limit"));
        }
        let mut worker = Self::spawn(executable)?;
        let request = serde_json::to_vec(&LoadRequest {
            schema_version: 1,
            model_id: model_id.into(),
            directory: model.into(),
        })
        .map_err(|_| protocol("Invalid worker model request"))?;
        let response = worker.request(1, &request, cancel, budget)?;
        if response.0 != 1 || !response.1.is_empty() {
            return Err(protocol("Unexpected model load response"));
        }
        Ok(worker)
    }
    pub(crate) fn transcribe(
        &mut self,
        audio: &[f32],
        hints: &FrozenRecognitionHints,
        cancel: &CancellationToken,
        budget: Duration,
    ) -> Result<String> {
        if audio.len() > MAX_AUDIO_BYTES / 4 || audio.iter().any(|x| !x.is_finite()) {
            return Err(SpeechError::InvalidAudio);
        }
        let mut body = encode_inference(audio, hints)?;
        let result = self.request(3, &body, cancel, budget.min(DEADLINE));
        body.fill(0);
        let (kind, body) = result?;
        if kind != 2 {
            return Err(protocol("Unexpected transcript response"));
        }
        String::from_utf8(body).map_err(|_| protocol("Invalid transcript encoding"))
    }
}

fn monitor_parent_lifetime(parent_pid: u32) -> Result<()> {
    if parent_pid <= 1 || parent_pid > i32::MAX as u32 {
        return Err(protocol("Invalid worker parent PID"));
    }
    thread::spawn(move || loop {
        // SAFETY: getppid takes no arguments, cannot fail and is async-signal-safe.
        // Reparenting is observable even while another thread is stuck inside native ONNX.
        let current_parent = unsafe { libc::getppid() } as u32;
        if current_parent != parent_pid {
            std::process::exit(1);
        }
        thread::sleep(Duration::from_millis(50));
    });
    Ok(())
}

/// Called by the host executable before any Tauri initialization. Reads only
/// inherited stdin and sends bounded results to inherited stdout. Parent kills
/// this process at 60 seconds or on cancellation, including native hangs.
pub fn run_worker() -> Result<()> {
    let parent_pid = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| protocol("Missing worker parent PID"))?;
    monitor_parent_lifetime(parent_pid)?;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut model: Option<LoadedModel> = None;
    let mut loaded_id = String::new();
    loop {
        let (kind, body) = read_frame(&mut input, MAX_AUDIO_BYTES + MAX_OPTIONS_BYTES + 4)?;
        let result: Result<(u8, Vec<u8>)> = match (kind, model.as_mut()) {
            (1, None) if body.len() <= MAX_PATH_BYTES => {
                let request: LoadRequest = serde_json::from_slice(&body)
                    .map_err(|_| protocol("Invalid worker load request"))?;
                if request.schema_version != 1 {
                    return Err(protocol("Unsupported worker protocol"));
                }
                let artifact = crate::SpeechService::artifact(&request.model_id)?;
                let path = Path::new(&request.directory);
                if !path.is_absolute() || !fs::symlink_metadata(path)?.is_dir() {
                    return Err(protocol("Invalid worker model directory"));
                }
                std::panic::catch_unwind(|| match artifact.engine {
                    crate::SpeechEngine::ParakeetOnnx => {
                        ParakeetModel::load(path, &Quantization::Int8).map(LoadedModel::Parakeet)
                    }
                    crate::SpeechEngine::WhisperCpp => WhisperEngine::load_with_params(
                        &path.join(crate::catalog::files(artifact)[0].0),
                        WhisperLoadParams {
                            use_gpu: false,
                            flash_attn: false,
                            ..WhisperLoadParams::default()
                        },
                    )
                    .map(LoadedModel::Whisper),
                })
                .map_err(|_| protocol("Native model load panicked"))?
                .map_err(crate::runtime_error)
                .map(|loaded| {
                    model = Some(loaded);
                    loaded_id = request.model_id;
                    (1, Vec::new())
                })
            }
            (3, Some(loaded)) => {
                let (audio, initial_prompt) = decode_inference(&body, &loaded_id)?;
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    match loaded {
                        LoadedModel::Parakeet(engine) => {
                            engine.transcribe_with(&audio, &ParakeetParams::default())
                        }
                        LoadedModel::Whisper(engine) => engine
                            .transcribe_with(
                                &audio,
                                &WhisperInferenceParams {
                                    initial_prompt,
                                    ..WhisperInferenceParams::default()
                                },
                            )
                            .map(|mut result| {
                                // transcribe-rs's convenience text trims whitespace;
                                // preserve the raw recognizer segments for Original.
                                if let Some(segments) = result.segments.as_ref() {
                                    result.text =
                                        segments.iter().map(|s| s.text.as_str()).collect();
                                }
                                result
                            }),
                    }
                }))
                .map_err(|_| protocol("Native model inference panicked"))?
                .map_err(crate::runtime_error)
                .and_then(|result| {
                    if result.text.len() > MAX_TEXT_BYTES {
                        return Err(protocol("Recognizer output exceeds 64 KiB"));
                    }
                    Ok((2, result.text.into_bytes()))
                })
            }
            _ => return Err(protocol("Invalid worker command")),
        };
        match result {
            Ok((kind, body)) => write_frame(&mut output, kind, &body)?,
            Err(e) => {
                let text = e.to_string();
                let mut end = text.len().min(4096);
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                write_frame(&mut output, 3, &text.as_bytes()[..end])?;
                return Err(e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_inference_protocol_carries_frozen_hints_and_rejects_wrong_engines() {
        let hints = FrozenRecognitionHints::new(crate::WHISPER_ID, &["Bower Hall".into()]).unwrap();
        let body = encode_inference(&[0.1, -0.2], &hints).unwrap();
        let (audio, prompt) = decode_inference(&body, crate::WHISPER_ID).unwrap();
        assert_eq!(audio, [0.1, -0.2]);
        assert_eq!(prompt.as_deref(), Some("Bower Hall"));
        assert!(decode_inference(&body, crate::PARAKEET_ID).is_err());
        assert!(decode_inference(&body[..5], crate::WHISPER_ID).is_err());
        assert!(decode_inference(&[255; 4], crate::WHISPER_ID).is_err());
        let no_hints = FrozenRecognitionHints::new(crate::PARAKEET_ID, &[]).unwrap();
        assert!(decode_inference(
            &encode_inference(&[0.0], &no_hints).unwrap(),
            crate::PARAKEET_ID
        )
        .unwrap()
        .1
        .is_none());
    }
    #[test]
    fn hint_transport_preserves_valid_resampler_ringing_without_clipping_or_rejection() {
        // Raw PCM is bounded before the sinc filter. Its finite output may
        // legitimately overshoot unity at a step; the old worker accepted it.
        let input = (0..4800)
            .map(|i| if i < 2400 { -1.0 } else { 1.0 })
            .collect::<Vec<_>>();
        let audio = crate::resample_to_16khz(&input, 48_000, &CancellationToken::new()).unwrap();
        assert!(audio.iter().any(|x| x.abs() > 1.0));
        let hints = FrozenRecognitionHints::new(crate::PARAKEET_ID, &[]).unwrap();
        let (decoded, prompt) = decode_inference(
            &encode_inference(&audio, &hints).unwrap(),
            crate::PARAKEET_ID,
        )
        .unwrap();
        assert_eq!(decoded, audio);
        assert!(prompt.is_none());
    }
    // This test binary is its own subprocess harness. Environment is set only
    // on child Commands; normal test runs never enter a probe role.
    #[test]
    fn parent_death_probe() {
        let Ok(role) = std::env::var("JARGON_LIFETIME_PROBE") else {
            return;
        };
        let path = std::path::PathBuf::from(std::env::var("JARGON_LIFETIME_PATH").unwrap());
        if role == "parent" {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "worker::tests::parent_death_probe",
                    "--nocapture",
                ])
                .env("JARGON_LIFETIME_PROBE", "child")
                .env("JARGON_LIFETIME_PARENT", std::process::id().to_string())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            fs::write(path.join("pid"), child.id().to_string()).unwrap();
            // Host is killed by the orchestrator while the child is stalled.
            let _ = child.wait();
        } else {
            monitor_parent_lifetime(
                std::env::var("JARGON_LIFETIME_PARENT")
                    .unwrap()
                    .parse()
                    .unwrap(),
            )
            .unwrap();
            fs::write(path.join("ready"), b"ready").unwrap();
            thread::sleep(Duration::from_secs(30));
        }
    }
    #[test]
    fn stalled_child_exits_when_parent_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        let mut parent = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "worker::tests::parent_death_probe",
                "--nocapture",
            ])
            .env("JARGON_LIFETIME_PROBE", "parent")
            .env("JARGON_LIFETIME_PATH", dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !dir.path().join("ready").exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let ready = dir.path().join("ready").exists();
        let pid = fs::read_to_string(dir.path().join("pid"))
            .ok()
            .and_then(|s| s.parse::<i32>().ok());
        parent.kill().unwrap();
        parent.wait().unwrap();
        assert!(ready, "child monitor never armed");
        let pid = pid.unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            // SAFETY: signal 0 only probes whether `pid` still exists; no pointers cross.
            if unsafe { libc::kill(pid, 0) } != 0 {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: plain syscall; `pid` is the stalled worker this probe spawned.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
        panic!("stalled worker outlived terminated parent");
    }
    #[test]
    fn bounded_frames_reject_oversized_and_truncated_input() {
        let mut too_large = &[2, 255, 255, 255, 127][..];
        assert!(read_frame(&mut too_large, MAX_TEXT_BYTES).is_err());
        let mut truncated = &[2, 4, 0, 0, 0, 1][..];
        assert!(read_frame(&mut truncated, MAX_TEXT_BYTES).is_err());
    }
    #[cfg(unix)]
    fn stalled_worker() -> (tempfile::TempDir, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stall");
        fs::write(&path, b"#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        (dir, path)
    }
    #[test]
    #[cfg(unix)]
    fn blocked_protocol_read_and_write_have_real_killable_deadlines() {
        for payload_size in [0, MAX_AUDIO_BYTES] {
            let (_dir, path) = stalled_worker();
            let mut worker = EngineWorker::spawn(&path).unwrap();
            let start = Instant::now();
            assert!(matches!(
                worker.request(
                    2,
                    &vec![0; payload_size],
                    &CancellationToken::new(),
                    Duration::from_millis(40)
                ),
                Err(SpeechError::Timeout)
            ));
            assert!(worker.child.lock().unwrap().try_wait().unwrap().is_some());
            drop(worker);
            assert!(start.elapsed() < Duration::from_secs(1));
        }
    }
    #[test]
    #[cfg(unix)]
    fn blocked_load_cancellation_returns_after_child_reap() {
        let (_dir, path) = stalled_worker();
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let timer = thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            trigger.cancel();
        });
        let start = Instant::now();
        let result = EngineWorker::load(
            &path,
            Path::new("/tmp"),
            crate::PARAKEET_ID,
            &cancel,
            Duration::from_secs(60),
        );
        assert!(matches!(result, Err(SpeechError::Cancelled)));
        timer.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn crashed_worker_returns_typed_error() {
        assert!(matches!(
            EngineWorker::load(
                Path::new("/usr/bin/false"),
                Path::new("/tmp"),
                crate::PARAKEET_ID,
                &CancellationToken::new(),
                Duration::from_secs(1)
            ),
            Err(SpeechError::WorkerCrashed(_))
        ));
    }
    /// Waits, up to a deadline far beyond any budget used here, for the watchdog to record why
    /// it stopped the child.
    fn fired(watchdog: &Watchdog) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while watchdog.reason.load(Ordering::Acquire) == 0 {
            if Instant::now() >= deadline {
                return false;
            }
            thread::yield_now();
        }
        true
    }
    #[test]
    fn watchdog_kills_and_reaps_real_hung_process() {
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let child = Arc::new(Mutex::new(child));
        let start = Instant::now();
        let watchdog = Watchdog::new(
            child.clone(),
            CancellationToken::new(),
            Duration::from_millis(40),
        );
        assert!(fired(&watchdog));
        assert_eq!(watchdog.finish(), 2);
        assert!(child.lock().unwrap().try_wait().unwrap().is_some());
        assert!(start.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn cancellation_kills_and_reaps_real_process() {
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let child = Arc::new(Mutex::new(child));
        let cancel = CancellationToken::new();
        let watchdog = Watchdog::new(child.clone(), cancel.clone(), Duration::from_secs(60));
        cancel.cancel();
        assert!(fired(&watchdog));
        assert_eq!(watchdog.finish(), 1);
        assert!(child.lock().unwrap().try_wait().unwrap().is_some());
    }
}
