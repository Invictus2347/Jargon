//! Native-only bounded microphone capture. No permission mutation, VAD, resampling,
//! persistence, external submission, or renderer audio transport occurs here.
//! Calls other than `snapshot` block: invoke them on a native blocking executor.
//! Construction and device enumeration do not activate the microphone.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rtrb::{Consumer, Producer, RingBuffer};
use std::{
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

pub const MAX_CAPTURE_SECONDS: usize = 120;
const POLL: Duration = Duration::from_millis(5);
/// Poll interval while the user is waiting on the worker: the first sample after a start
/// and the boundary block after a stop. A 5 ms tick added 0-5 ms to each of those moments.
const WAITING_POLL: Duration = Duration::from_millis(1);
const ARM_TIMEOUT: Duration = Duration::from_secs(5);
const OPEN_TIMEOUT: Duration = Duration::from_secs(10);
const STALL_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_TIMEOUT: Duration = Duration::from_millis(300);
const METER_INTERVAL: Duration = Duration::from_millis(34);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    Busy,
    Cancelled,
    NotRecording,
    NotReady,
    DeviceNotFound,
    UnsupportedFormat,
    DeviceUnavailable(String),
    StartTimeout,
    StreamFailed,
    StreamStalled,
    BufferOverflow,
    CommandTimeout,
    WorkerStopped,
}
impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceUnavailable(reason) => write!(f, "Microphone unavailable: {reason}"),
            Self::StartTimeout => write!(f, "Microphone did not become ready. Check its macOS permission and connection, then retry."),
            Self::CommandTimeout => write!(f, "Microphone did not respond. Cancel the recording and restart Jargon before retrying."),
            _ => write!(f, "Microphone capture: {self:?}"),
        }
    }
}
impl std::error::Error for CaptureError {}

#[derive(Debug)]
pub struct AudioBuffer {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureInfo {
    pub sample_rate: u32,
    pub channels: u16,
    pub device_id: String,
}
/// IDs are native stable device IDs (CoreAudio UID on macOS). Re-enumerate
/// after hardware changes; a disconnected saved UID is rejected, never reassigned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CaptureStatus {
    Idle,
    Arming,
    Recording,
    LimitReached,
    Failed,
}
#[derive(Debug, Clone, Copy)]
pub struct CaptureSnapshot {
    pub status: CaptureStatus,
    /// RMS mapped from -60..-6 dBFS to 0..1. Peak is linear 0..1.
    pub level: f32,
    pub peak: f32,
    pub clipping: bool,
    pub elapsed_ms: u64,
    pub sample_timestamp_ms: u64,
    pub sequence: u64,
}

struct Shared {
    fence: AtomicU64,
    status: AtomicU8,
    level: AtomicU32,
    peak: AtomicU32,
    clipping: AtomicBool,
    elapsed: AtomicU64,
    timestamp: AtomicU64,
    sequence: AtomicU64,
    origin: Instant,
    last_error: Mutex<Option<CaptureError>>,
}
impl Shared {
    fn new() -> Self {
        Self {
            fence: AtomicU64::new(0),
            status: AtomicU8::new(0),
            level: AtomicU32::new(0),
            peak: AtomicU32::new(0),
            clipping: AtomicBool::new(false),
            elapsed: AtomicU64::new(0),
            timestamp: AtomicU64::new(0),
            sequence: AtomicU64::new(0),
            origin: Instant::now(),
            last_error: Mutex::new(None),
        }
    }
    fn status(&self, status: CaptureStatus) {
        self.status.store(status as u8, Ordering::Release);
    }
    fn clear_meter(&self) {
        self.level.store(0, Ordering::Relaxed);
        self.peak.store(0, Ordering::Relaxed);
        self.clipping.store(false, Ordering::Relaxed);
        self.elapsed.store(0, Ordering::Relaxed);
        self.timestamp.store(0, Ordering::Relaxed);
    }
}
type Reply<T> = mpsc::Sender<Result<T, CaptureError>>;
enum Command {
    Start(Option<String>, u64, Reply<CaptureInfo>),
    Stop(Reply<AudioBuffer>),
    Cancel(Reply<()>),
    Devices(Reply<Vec<InputDevice>>),
    Shutdown,
}

/// Send + Sync handle. CPAL's platform-specific stream never leaves its thread.
/// `start` acknowledges only after a callback supplies at least one complete frame.
/// Concurrent starts return Busy. Cancel invalidates callbacks before queueing work.
pub struct Recorder {
    tx: mpsc::SyncSender<Command>,
    shared: Arc<Shared>,
    join: Option<thread::JoinHandle<()>>,
}
impl Recorder {
    pub fn new() -> Result<Self, CaptureError> {
        let (tx, rx) = mpsc::sync_channel(16);
        let shared = Arc::new(Shared::new());
        let state = shared.clone();
        let join = thread::Builder::new()
            .name("jargon-microphone".into())
            .spawn(move || worker(rx, state))
            .map_err(|_| CaptureError::WorkerStopped)?;
        Ok(Self {
            tx,
            shared,
            join: Some(join),
        })
    }
    fn request<T>(
        &self,
        command: impl FnOnce(Reply<T>) -> Command,
        timeout: Duration,
        timeout_error: CaptureError,
    ) -> Result<T, CaptureError> {
        let (tx, rx) = mpsc::channel();
        self.tx.try_send(command(tx)).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => CaptureError::Busy,
            mpsc::TrySendError::Disconnected(_) => CaptureError::WorkerStopped,
        })?;
        match rx.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(timeout_error),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(CaptureError::WorkerStopped),
        }
    }
    pub fn list_devices(&self) -> Result<Vec<InputDevice>, CaptureError> {
        self.request(Command::Devices, OPEN_TIMEOUT, CaptureError::CommandTimeout)
    }
    pub fn start(&self, device_id: Option<String>) -> Result<CaptureInfo, CaptureError> {
        self.start_with_timeout(device_id, OPEN_TIMEOUT)
    }
    fn start_with_timeout(
        &self,
        device_id: Option<String>,
        timeout: Duration,
    ) -> Result<CaptureInfo, CaptureError> {
        let fence = self.shared.fence.load(Ordering::Acquire);
        let result = self.request(
            |reply| Command::Start(device_id, fence, reply),
            timeout,
            CaptureError::StartTimeout,
        );
        if result == Err(CaptureError::StartTimeout) {
            self.fail_unresponsive(CaptureError::StartTimeout);
        }
        result
    }
    pub fn stop(&self) -> Result<AudioBuffer, CaptureError> {
        let result = self.request(
            Command::Stop,
            STOP_TIMEOUT + Duration::from_millis(100),
            CaptureError::CommandTimeout,
        );
        if matches!(result, Err(CaptureError::CommandTimeout)) {
            self.fail_unresponsive(CaptureError::CommandTimeout);
        }
        result
    }
    pub fn cancel(&self) -> Result<(), CaptureError> {
        self.shared.fence.fetch_add(1, Ordering::AcqRel);
        let result = self.request(Command::Cancel, STOP_TIMEOUT, CaptureError::CommandTimeout);
        if result == Err(CaptureError::CommandTimeout) {
            self.fail_unresponsive(CaptureError::CommandTimeout);
        }
        result
    }
    fn fail_unresponsive(&self, error: CaptureError) {
        self.shared.fence.fetch_add(1, Ordering::AcqRel);
        self.shared.clear_meter();
        self.shared.status(CaptureStatus::Failed);
        *self
            .shared
            .last_error
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(error);
    }
    pub fn last_error(&self) -> Option<CaptureError> {
        self.shared
            .last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn snapshot(&self) -> CaptureSnapshot {
        let status = match self.shared.status.load(Ordering::Acquire) {
            1 => CaptureStatus::Arming,
            2 => CaptureStatus::Recording,
            3 => CaptureStatus::LimitReached,
            4 => CaptureStatus::Failed,
            _ => CaptureStatus::Idle,
        };
        // Staleness only changes visualization; it never fabricates a lifecycle event.
        let timestamp = self.shared.timestamp.load(Ordering::Relaxed);
        let age = (self.shared.origin.elapsed().as_millis() as u64).saturating_sub(timestamp);
        let visible = status == CaptureStatus::Recording && age <= 200;
        CaptureSnapshot {
            status,
            level: if visible {
                f32::from_bits(self.shared.level.load(Ordering::Relaxed))
            } else {
                0.0
            },
            peak: if visible {
                f32::from_bits(self.shared.peak.load(Ordering::Relaxed))
            } else {
                0.0
            },
            clipping: visible && self.shared.clipping.load(Ordering::Relaxed),
            elapsed_ms: self.shared.elapsed.load(Ordering::Relaxed),
            sample_timestamp_ms: timestamp,
            sequence: self.shared.sequence.load(Ordering::Acquire),
        }
    }
}
impl Drop for Recorder {
    fn drop(&mut self) {
        self.shared.fence.fetch_add(1, Ordering::AcqRel);
        let _ = self.tx.try_send(Command::Shutdown);
        if let Some(join) = self.join.take() {
            let deadline = Instant::now() + STOP_TIMEOUT;
            while !join.is_finished() && Instant::now() < deadline {
                thread::sleep(POLL);
            }
            if join.is_finished() {
                let _ = join.join();
            }
        }
    }
}

#[derive(Default)]
struct Transport {
    first: AtomicBool,
    stop_requested: AtomicBool,
    stopped: AtomicBool,
    failed: AtomicBool,
    overflow: AtomicBool,
    limit: AtomicBool,
    frames: AtomicU64,
    last_sample_ms: AtomicU64,
}
struct Callback {
    producer: Producer<f32>,
    transport: Arc<Transport>,
    shared: Arc<Shared>,
    fence: u64,
    channels: usize,
    sample_rate: u32,
    frames: usize,
    max_frames: usize,
    last_meter: Instant,
}
impl Callback {
    /// This real-time path never locks, logs, allocates, sends on a channel or blocks.
    fn input<T: cpal::SizedSample>(&mut self, data: &[T])
    where
        f32: cpal::FromSample<T>,
    {
        if self.shared.fence.load(Ordering::Acquire) != self.fence
            || self.transport.stopped.load(Ordering::Acquire)
        {
            return;
        }
        let mut squares = 0.0_f64;
        let mut peak = 0.0_f32;
        let mut count = 0;
        for frame in data.chunks_exact(self.channels) {
            if self.frames == self.max_frames {
                self.transport.limit.store(true, Ordering::Release);
                self.transport.stopped.store(true, Ordering::Release);
                break;
            }
            let sample = downmix(frame);
            if self.producer.push(sample).is_err() {
                self.transport.overflow.store(true, Ordering::Release);
                self.transport.stopped.store(true, Ordering::Release);
                break;
            }
            self.frames += 1;
            count += 1;
            squares += f64::from(sample) * f64::from(sample);
            peak = peak.max(sample.abs());
        }
        if self.frames == self.max_frames {
            self.transport.limit.store(true, Ordering::Release);
            self.transport.stopped.store(true, Ordering::Release);
        }
        if count > 0 {
            self.transport
                .frames
                .store(self.frames as u64, Ordering::Release);
            let now_ms = self.shared.origin.elapsed().as_millis() as u64;
            self.transport
                .last_sample_ms
                .store(now_ms, Ordering::Release);
            self.transport.first.store(true, Ordering::Release);
            if self.last_meter.elapsed() >= METER_INTERVAL {
                let rms = (squares / count as f64).sqrt() as f32;
                self.shared
                    .level
                    .store(normalized_rms(rms).to_bits(), Ordering::Relaxed);
                self.shared.peak.store(peak.to_bits(), Ordering::Relaxed);
                self.shared.clipping.store(peak >= 0.999, Ordering::Relaxed);
                self.shared.elapsed.store(
                    self.frames as u64 * 1000 / u64::from(self.sample_rate),
                    Ordering::Relaxed,
                );
                self.shared.timestamp.store(now_ms, Ordering::Relaxed);
                self.shared.sequence.fetch_add(1, Ordering::Release);
                self.last_meter = Instant::now();
            }
        }
        if self.transport.stop_requested.load(Ordering::Acquire) {
            self.transport.stopped.store(true, Ordering::Release);
        }
    }
}
fn downmix<T: cpal::SizedSample>(frame: &[T]) -> f32
where
    f32: cpal::FromSample<T>,
{
    use cpal::Sample;
    let sum: f64 = frame
        .iter()
        .map(|sample| {
            let value = f32::from_sample(*sample);
            if value.is_finite() {
                f64::from(value.clamp(-1.0, 1.0))
            } else {
                0.0
            }
        })
        .sum();
    (sum / frame.len() as f64) as f32
}
fn normalized_rms(rms: f32) -> f32 {
    if rms <= 0.0 || !rms.is_finite() {
        0.0
    } else {
        ((20.0 * rms.log10() + 60.0) / 54.0).clamp(0.0, 1.0)
    }
}
struct Active {
    stream: Option<cpal::Stream>,
    consumer: Consumer<f32>,
    transport: Arc<Transport>,
    info: CaptureInfo,
    audio: Vec<f32>,
    max_frames: usize,
    fence: u64,
    arm_started: Instant,
    first_reply: Option<Reply<CaptureInfo>>,
    stop_reply: Option<(Reply<AudioBuffer>, Instant)>,
}
impl Active {
    fn drain(&mut self) {
        // At most two seconds are queued, and the total recording is preallocated.
        while self.audio.len() < self.max_frames {
            match self.consumer.pop() {
                Ok(sample) => self.audio.push(sample),
                Err(_) => break,
            }
        }
    }
    fn release(&mut self) {
        self.transport.stopped.store(true, Ordering::Release);
        self.stream.take();
        self.drain();
    }
    fn abort(mut self, error: CaptureError) {
        self.release();
        if let Some(reply) = self.first_reply.take() {
            let _ = reply.send(Err(error.clone()));
        }
        if let Some((reply, _)) = self.stop_reply.take() {
            let _ = reply.send(Err(error));
        }
        self.audio.fill(0.0);
        while self.consumer.pop().is_ok() {}
    }
    fn finish(mut self) -> AudioBuffer {
        self.release();
        AudioBuffer {
            samples: self.audio,
            sample_rate: self.info.sample_rate,
        }
    }
}
fn devices() -> Result<Vec<(InputDevice, cpal::Device)>, CaptureError> {
    let host = cpal::default_host();
    let default = host
        .default_input_device()
        .and_then(|device| device.id().ok());
    host.input_devices()
        .map_err(|e| CaptureError::DeviceUnavailable(e.to_string()))?
        .map(|device| {
            let name = device
                .description()
                .map_err(|e| CaptureError::DeviceUnavailable(e.to_string()))?
                .name()
                .to_owned();
            let id = device
                .id()
                .map_err(|e| CaptureError::DeviceUnavailable(e.to_string()))?;
            let is_default = default.as_ref() == Some(&id);
            Ok((
                InputDevice {
                    id: id.to_string(),
                    name,
                    is_default,
                },
                device,
            ))
        })
        .collect()
}
fn open(
    device_id: Option<String>,
    fence: u64,
    shared: Arc<Shared>,
) -> Result<Active, CaptureError> {
    let (id, device) = match device_id {
        Some(id) => {
            let stable_id = id
                .parse::<cpal::DeviceId>()
                .map_err(|_| CaptureError::DeviceNotFound)?;
            let device = cpal::default_host()
                .device_by_id(&stable_id)
                .ok_or(CaptureError::DeviceNotFound)?;
            // A known output-only device must never be accepted as an input selection.
            device
                .default_input_config()
                .map_err(|_| CaptureError::DeviceNotFound)?;
            (stable_id.to_string(), device)
        }
        None => {
            let device = cpal::default_host()
                .default_input_device()
                .ok_or(CaptureError::DeviceNotFound)?;
            ("system-default".into(), device)
        }
    };
    let supported = device
        .default_input_config()
        .map_err(|error| CaptureError::DeviceUnavailable(error.to_string()))?;
    let config: cpal::StreamConfig = supported.clone().into();
    let rate = config.sample_rate;
    if !(8_000..=192_000).contains(&rate) || !(1..=32).contains(&config.channels) {
        return Err(CaptureError::UnsupportedFormat);
    }
    let max_frames = rate as usize * MAX_CAPTURE_SECONDS;
    let (producer, consumer) = RingBuffer::new(rate as usize * 2);
    let transport = Arc::new(Transport::default());
    let control = shared.clone();
    let mut callback = Callback {
        producer,
        transport: transport.clone(),
        shared,
        fence,
        channels: config.channels as usize,
        sample_rate: rate,
        frames: 0,
        max_frames,
        last_meter: Instant::now() - METER_INTERVAL,
    };
    let errors = transport.clone();
    let error_callback = move |_error| {
        errors.failed.store(true, Ordering::Release);
    };
    macro_rules! build {
        ($kind:ty) => {
            device.build_input_stream(
                &config,
                move |data: &[$kind], _: &cpal::InputCallbackInfo| callback.input(data),
                error_callback,
                None,
            )
        };
    }
    let stream = match supported.sample_format() {
        cpal::SampleFormat::I8 => build!(i8),
        cpal::SampleFormat::I16 => build!(i16),
        cpal::SampleFormat::I32 => build!(i32),
        cpal::SampleFormat::I64 => build!(i64),
        cpal::SampleFormat::U8 => build!(u8),
        cpal::SampleFormat::U16 => build!(u16),
        cpal::SampleFormat::U32 => build!(u32),
        cpal::SampleFormat::U64 => build!(u64),
        cpal::SampleFormat::F32 => build!(f32),
        cpal::SampleFormat::F64 => build!(f64),
        _ => return Err(CaptureError::UnsupportedFormat),
    }
    .map_err(|error| CaptureError::DeviceUnavailable(error.to_string()))?;
    // Allocate all PCM storage before capture starts. A selected format is bounded above.
    let audio = Vec::with_capacity(max_frames);
    if control.fence.load(Ordering::Acquire) != fence {
        return Err(CaptureError::Cancelled);
    }
    stream
        .play()
        .map_err(|error| CaptureError::DeviceUnavailable(error.to_string()))?;
    Ok(Active {
        stream: Some(stream),
        consumer,
        transport,
        info: CaptureInfo {
            sample_rate: rate,
            channels: config.channels,
            device_id: id,
        },
        audio,
        max_frames,
        fence,
        arm_started: Instant::now(),
        first_reply: None,
        stop_reply: None,
    })
}
fn worker(rx: mpsc::Receiver<Command>, shared: Arc<Shared>) {
    worker_with_opener(rx, shared, open);
}
fn worker_with_opener(
    rx: mpsc::Receiver<Command>,
    shared: Arc<Shared>,
    opener: impl FnMut(Option<String>, u64, Arc<Shared>) -> Result<Active, CaptureError>,
) {
    let mut worker = Worker {
        shared,
        opener,
        active: None,
        last_error: None,
    };
    loop {
        let waiting = worker
            .active
            .as_ref()
            .is_some_and(|r| r.first_reply.is_some() || r.stop_reply.is_some());
        let command = match rx.recv_timeout(if waiting { WAITING_POLL } else { POLL }) {
            Ok(command) => Some(command),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(Command::Shutdown),
        };
        if let Some(command) = command {
            if !worker.handle(command) {
                break;
            }
        }
        worker.tick();
    }
}
/// State owned by the capture thread: at most one recording, and the error that ended the
/// last one until the next start or cancel clears it.
struct Worker<O> {
    shared: Arc<Shared>,
    opener: O,
    active: Option<Active>,
    last_error: Option<CaptureError>,
}
impl<O> Worker<O>
where
    O: FnMut(Option<String>, u64, Arc<Shared>) -> Result<Active, CaptureError>,
{
    /// Applies one command; false once the worker must exit.
    fn handle(&mut self, command: Command) -> bool {
        match command {
            Command::Shutdown => {
                if let Some(active) = self.active.take() {
                    active.abort(CaptureError::Cancelled);
                }
                self.shared.status(CaptureStatus::Idle);
                return false;
            }
            Command::Devices(reply) => {
                let _ = reply
                    .send(devices().map(|items| items.into_iter().map(|(info, _)| info).collect()));
            }
            Command::Start(id, fence, reply) => self.start(id, fence, reply),
            Command::Cancel(reply) => {
                if let Some(active) = self.active.take() {
                    active.abort(CaptureError::Cancelled);
                }
                self.shared.clear_meter();
                self.shared.status(CaptureStatus::Idle);
                self.set_last_error(None);
                let _ = reply.send(Ok(()));
            }
            Command::Stop(reply) => self.stop(reply),
        }
        true
    }
    fn start(&mut self, id: Option<String>, fence: u64, reply: Reply<CaptureInfo>) {
        if self.active.is_some() {
            let _ = reply.send(Err(CaptureError::Busy));
            return;
        }
        if fence != self.shared.fence.load(Ordering::Acquire) {
            let _ = reply.send(Err(CaptureError::Cancelled));
            return;
        }
        self.shared.clear_meter();
        self.shared.status(CaptureStatus::Arming);
        self.set_last_error(None);
        let opened = (self.opener)(id, fence, self.shared.clone());
        let current = fence == self.shared.fence.load(Ordering::Acquire);
        match opened {
            Ok(mut opened) => {
                opened.first_reply = Some(reply);
                if current {
                    self.active = Some(opened);
                } else {
                    opened.abort(CaptureError::Cancelled);
                }
            }
            Err(_) if !current => {
                let _ = reply.send(Err(CaptureError::Cancelled));
            }
            Err(error) => {
                self.record_failure(error.clone());
                let _ = reply.send(Err(error));
            }
        }
    }
    fn stop(&mut self, reply: Reply<AudioBuffer>) {
        match self.active.take() {
            None => {
                let _ = reply.send(Err(self
                    .last_error
                    .clone()
                    .unwrap_or(CaptureError::NotRecording)));
            }
            Some(recording) if recording.first_reply.is_some() => {
                recording.abort(CaptureError::Cancelled);
                self.shared.status(CaptureStatus::Idle);
                let _ = reply.send(Err(CaptureError::NotReady));
            }
            Some(recording) if recording.stop_reply.is_some() => {
                let _ = reply.send(Err(CaptureError::Busy));
                self.active = Some(recording);
            }
            Some(mut recording) => {
                recording
                    .transport
                    .stop_requested
                    .store(true, Ordering::Release);
                recording.stop_reply = Some((reply, Instant::now()));
                self.active = Some(recording);
            }
        }
    }
    /// Advances the active recording: drains audio, answers a pending start or stop, and
    /// ends it on cancellation, stream failure, overflow, timeouts or the length limit.
    fn tick(&mut self) {
        let Some(mut recording) = self.active.take() else {
            return;
        };
        if recording.fence != self.shared.fence.load(Ordering::Acquire) {
            recording.abort(CaptureError::Cancelled);
            self.shared.clear_meter();
            self.shared.status(CaptureStatus::Idle);
            return;
        }
        if recording.transport.failed.load(Ordering::Acquire) {
            return self.fail(recording, CaptureError::StreamFailed);
        }
        if recording.transport.overflow.load(Ordering::Acquire) {
            return self.fail(recording, CaptureError::BufferOverflow);
        }
        recording.drain();
        if recording.transport.first.load(Ordering::Acquire) {
            if let Some(reply) = recording.first_reply.take() {
                self.shared.status(CaptureStatus::Recording);
                let _ = reply.send(Ok(recording.info.clone()));
            }
        } else if recording.arm_started.elapsed() >= ARM_TIMEOUT {
            return self.fail(recording, CaptureError::StartTimeout);
        }
        let stopped = recording.transport.stopped.load(Ordering::Acquire);
        if let Some((reply, _)) = recording
            .stop_reply
            .take_if(|(_, requested)| stopped || requested.elapsed() >= STOP_TIMEOUT)
        {
            let audio = recording.finish();
            self.shared.clear_meter();
            self.shared.status(CaptureStatus::Idle);
            let _ = reply.send(Ok(audio));
            return;
        }
        if recording.transport.limit.load(Ordering::Acquire)
            || recording.arm_started.elapsed() >= Duration::from_secs(MAX_CAPTURE_SECONDS as u64)
        {
            recording.release();
            self.shared.status(CaptureStatus::LimitReached);
            self.shared.elapsed.store(
                recording.audio.len() as u64 * 1000 / u64::from(recording.info.sample_rate),
                Ordering::Relaxed,
            );
        } else if recording.first_reply.is_none() && recording.stream.is_some() {
            let sample_age = (self.shared.origin.elapsed().as_millis() as u64)
                .saturating_sub(recording.transport.last_sample_ms.load(Ordering::Acquire));
            if sample_age >= STALL_TIMEOUT.as_millis() as u64 {
                return self.fail(recording, CaptureError::StreamStalled);
            }
        }
        self.active = Some(recording);
    }
    fn fail(&mut self, recording: Active, error: CaptureError) {
        recording.abort(error.clone());
        self.record_failure(error);
    }
    fn record_failure(&mut self, error: CaptureError) {
        *self
            .shared
            .last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(error.clone());
        self.shared.status(CaptureStatus::Failed);
        self.last_error = Some(error);
    }
    fn set_last_error(&mut self, error: Option<CaptureError>) {
        *self
            .shared
            .last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = error.clone();
        self.last_error = error;
    }
}

#[cfg(test)]
mod tests;
