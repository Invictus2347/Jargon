use super::*;

fn fixture(
    channels: usize,
    max_frames: usize,
    capacity: usize,
) -> (Callback, Consumer<f32>, Arc<Shared>) {
    let shared = Arc::new(Shared::new());
    let (producer, consumer) = RingBuffer::new(capacity);
    let callback = Callback {
        producer,
        transport: Arc::new(Transport::default()),
        shared: shared.clone(),
        fence: 0,
        channels,
        sample_rate: 48_000,
        frames: 0,
        max_frames,
        last_meter: Instant::now() - METER_INTERVAL,
    };
    (callback, consumer, shared)
}

#[test]
fn signed_unsigned_float_conversion_and_multichannel_downmix() {
    assert_eq!(downmix(&[i16::MIN, i16::MAX]), -1.0 / 65536.0);
    assert_eq!(downmix(&[0_u16, 32768, 65535]), -1.0 / 98304.0);
    assert_eq!(downmix(&[1.0_f32, -1.0, 0.5, -0.5]), 0.0);
    assert_eq!(downmix(&[f32::NAN, f32::INFINITY, 0.6]), 0.2);
    assert_eq!(downmix(&[2.0_f64, -3.0]), 0.0);
}
#[test]
fn first_complete_frame_arms_even_for_real_silence_without_fabricated_level() {
    let (mut callback, mut consumer, shared) = fixture(2, 100, 100);
    callback.input(&[] as &[f32]);
    callback.input(&[0.2_f32]);
    assert!(!callback.transport.first.load(Ordering::Acquire));
    callback.input(&[0.0_f32, 0.0]);
    assert!(callback.transport.first.load(Ordering::Acquire));
    assert_eq!(consumer.pop(), Ok(0.0));
    assert_eq!(f32::from_bits(shared.level.load(Ordering::Relaxed)), 0.0);
    assert_eq!(shared.sequence.load(Ordering::Acquire), 1);
}
#[test]
fn callback_preserves_order_and_native_frame_count() {
    let (mut callback, mut consumer, _) = fixture(2, 100, 100);
    callback.input(&[0.2_f32, 0.4, -0.2, -0.4]);
    assert!((consumer.pop().unwrap() - 0.3).abs() < 1e-6);
    assert!((consumer.pop().unwrap() + 0.3).abs() < 1e-6);
    assert!(consumer.pop().is_err());
    assert_eq!(callback.transport.frames.load(Ordering::Acquire), 2);
    assert_eq!(callback.sample_rate, 48_000);
}
#[test]
fn callback_is_bounded_and_reports_overflow_instead_of_silent_audio_loss() {
    let (mut callback, mut consumer, _) = fixture(1, 100, 2);
    callback.input(&[0.1_f32, 0.2, 0.3, 0.4]);
    assert!(callback.transport.overflow.load(Ordering::Acquire));
    assert_eq!(callback.frames, 2);
    assert_eq!(consumer.pop(), Ok(0.1));
    assert_eq!(consumer.pop(), Ok(0.2));
    callback.input(&[0.5_f32]);
    assert!(consumer.pop().is_err());
}
#[test]
fn recording_limit_never_retains_more_than_budget() {
    let (mut callback, mut consumer, _) = fixture(1, 3, 100);
    callback.input(&[0.1_f32, 0.2, 0.3, 0.4, 0.5]);
    assert!(callback.transport.limit.load(Ordering::Acquire));
    assert_eq!(callback.frames, 3);
    for value in [0.1, 0.2, 0.3] {
        assert_eq!(consumer.pop(), Ok(value));
    }
    callback.input(&[0.5_f32]);
    assert!(consumer.pop().is_err());
}
#[test]
fn cancel_fence_discards_late_callbacks_and_does_not_arm() {
    let (mut callback, mut consumer, shared) = fixture(1, 100, 100);
    shared.fence.fetch_add(1, Ordering::AcqRel);
    callback.input(&[0.7_f32, 0.8]);
    assert!(consumer.pop().is_err());
    assert!(!callback.transport.first.load(Ordering::Acquire));
    assert_eq!(shared.sequence.load(Ordering::Acquire), 0);
}
#[test]
fn stop_keeps_one_boundary_block_then_rejects_late_blocks() {
    let (mut callback, mut consumer, _) = fixture(1, 100, 100);
    callback.input(&[0.1_f32]);
    callback
        .transport
        .stop_requested
        .store(true, Ordering::Release);
    callback.input(&[0.2_f32, 0.3]);
    callback.input(&[0.4_f32]);
    for value in [0.1, 0.2, 0.3] {
        assert_eq!(consumer.pop(), Ok(value));
    }
    assert!(consumer.pop().is_err());
    assert!(callback.transport.stopped.load(Ordering::Acquire));
}
#[test]
fn real_meter_is_normalized_clipping_aware_and_throttled() {
    let (mut callback, _, shared) = fixture(1, 100, 100);
    callback.input(&[1.0_f32]);
    assert_eq!(f32::from_bits(shared.level.load(Ordering::Relaxed)), 1.0);
    assert!(shared.clipping.load(Ordering::Relaxed));
    callback.input(&[0.0_f32]);
    assert_eq!(shared.sequence.load(Ordering::Acquire), 1);
    assert_eq!(normalized_rms(0.0), 0.0);
    assert_eq!(normalized_rms(0.001), 0.0);
    assert!((normalized_rms(0.01) - 20.0 / 54.0).abs() < 1e-6);
}

// Same command worker as production, injected stream construction only. These
// fixtures cannot enumerate/open a microphone or change an OS privacy grant.
fn simulated_recorder() -> (Arc<Recorder>, mpsc::Receiver<Callback>) {
    let shared = Arc::new(Shared::new());
    let (tx, rx) = mpsc::sync_channel(16);
    let (callback_tx, callback_rx) = mpsc::channel();
    let worker_shared = shared.clone();
    let join = thread::spawn(move || {
        worker_with_opener(rx, worker_shared, move |_, fence, shared| {
            let (producer, consumer) = RingBuffer::new(128);
            let transport = Arc::new(Transport::default());
            callback_tx
                .send(Callback {
                    producer,
                    transport: transport.clone(),
                    shared,
                    fence,
                    channels: 1,
                    sample_rate: 48_000,
                    frames: 0,
                    max_frames: 128,
                    last_meter: Instant::now() - METER_INTERVAL,
                })
                .unwrap();
            Ok(Active {
                stream: None,
                consumer,
                transport,
                info: CaptureInfo {
                    sample_rate: 48_000,
                    channels: 1,
                    device_id: "fixture".into(),
                },
                audio: Vec::with_capacity(128),
                max_frames: 128,
                fence,
                arm_started: Instant::now(),
                first_reply: None,
                stop_reply: None,
            })
        })
    });
    (
        Arc::new(Recorder {
            tx,
            shared,
            join: Some(join),
        }),
        callback_rx,
    )
}
fn begin(recorder: &Arc<Recorder>) -> mpsc::Receiver<Result<CaptureInfo, CaptureError>> {
    let recorder = recorder.clone();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = recorder.start(None);
        // Receiving the result must also mean this helper released its owner.
        // Otherwise the last-owner Drop test races the helper's Arc destructor.
        drop(recorder);
        let _ = tx.send(result);
    });
    rx
}
#[test]
fn real_worker_waits_for_first_sample_and_can_cancel_during_arm() {
    let (recorder, callbacks) = simulated_recorder();
    let started = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(recorder.snapshot().status, CaptureStatus::Arming);
    assert!(started.try_recv().is_err());
    assert_eq!(recorder.start(None), Err(CaptureError::Busy));
    recorder.cancel().unwrap();
    callback.input(&[0.5_f32]);
    assert_eq!(
        started.recv_timeout(Duration::from_secs(1)).unwrap(),
        Err(CaptureError::Cancelled)
    );
    assert_eq!(recorder.snapshot().status, CaptureStatus::Idle);
    assert_eq!(recorder.stop().unwrap_err(), CaptureError::NotRecording);
}
#[test]
fn real_worker_returns_native_pcm_and_cancel_allows_retry() {
    let (recorder, callbacks) = simulated_recorder();
    let first = begin(&recorder);
    let mut old = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    old.input(&[0.9_f32]);
    first.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    recorder.cancel().unwrap();
    let second = begin(&recorder);
    let mut current = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    old.input(&[0.8_f32]);
    current.input(&[0.1_f32, 0.2]);
    assert_eq!(
        second
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap()
            .sample_rate,
        48_000
    );
    let stopping = recorder.clone();
    let join = thread::spawn(move || stopping.stop());
    let deadline = Instant::now() + Duration::from_secs(1);
    while !current.transport.stop_requested.load(Ordering::Acquire) && Instant::now() < deadline {
        thread::yield_now();
    }
    assert!(current.transport.stop_requested.load(Ordering::Acquire));
    current.input(&[0.3_f32]);
    let result = join.join().unwrap().unwrap();
    assert_eq!(result.samples, vec![0.1, 0.2, 0.3]);
    assert_eq!(result.sample_rate, 48_000);
    assert_eq!(recorder.snapshot().status, CaptureStatus::Idle);
}
#[test]
fn real_worker_fault_clears_audio_and_reports_specific_recoverable_error() {
    let (recorder, callbacks) = simulated_recorder();
    let first = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    callback.input(&[0.5_f32]);
    first.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    callback.transport.failed.store(true, Ordering::Release);
    let deadline = Instant::now() + Duration::from_secs(1);
    while recorder.snapshot().status != CaptureStatus::Failed && Instant::now() < deadline {
        thread::yield_now();
    }
    assert_eq!(recorder.last_error(), Some(CaptureError::StreamFailed));
    assert_eq!(recorder.stop().unwrap_err(), CaptureError::StreamFailed);
    recorder.cancel().unwrap();
    assert_eq!(recorder.last_error(), None);
    let retry = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    callback.input(&[0.1_f32]);
    retry.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    recorder.cancel().unwrap();
}
#[test]
fn handle_is_send_sync_and_drop_stops_callbacks() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Recorder>();
    let (recorder, callbacks) = simulated_recorder();
    let first = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    callback.input(&[0.5_f32]);
    first.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    drop(recorder);
    let before = callback.frames;
    callback.input(&[0.7_f32]);
    assert_eq!(callback.frames, before);
}

#[test]
fn worker_limit_releases_capture_and_stop_returns_exact_bounded_audio() {
    let (recorder, callbacks) = simulated_recorder();
    let first = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    callback.input(&[0.1_f32; 128]);
    first.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let deadline = Instant::now() + Duration::from_secs(1);
    while recorder.snapshot().status != CaptureStatus::LimitReached && Instant::now() < deadline {
        thread::yield_now();
    }
    assert_eq!(recorder.snapshot().status, CaptureStatus::LimitReached);
    assert!(callback.transport.stopped.load(Ordering::Acquire));
    assert_eq!(recorder.stop().unwrap().samples, vec![0.1; 128]);
    assert_eq!(recorder.snapshot().status, CaptureStatus::Idle);
}
#[test]
fn stop_during_arming_does_not_produce_fabricated_empty_recording() {
    let (recorder, callbacks) = simulated_recorder();
    let first = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(recorder.stop().unwrap_err(), CaptureError::NotReady);
    assert_eq!(
        first.recv_timeout(Duration::from_secs(1)).unwrap(),
        Err(CaptureError::Cancelled)
    );
    callback.input(&[0.2_f32]);
    assert_eq!(callback.frames, 0);
    assert_eq!(recorder.snapshot().status, CaptureStatus::Idle);
}
#[test]
fn stop_without_further_callbacks_finishes_with_retained_audio() {
    let (recorder, callbacks) = simulated_recorder();
    let first = begin(&recorder);
    let mut callback = callbacks.recv_timeout(Duration::from_secs(1)).unwrap();
    callback.input(&[0.2_f32]);
    first.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let stopped = Instant::now();
    assert_eq!(recorder.stop().unwrap().samples, vec![0.2]);
    assert!(stopped.elapsed() < Duration::from_secs(1));
    assert!(callback.transport.stopped.load(Ordering::Acquire));
}
#[test]
fn microphone_open_denial_is_recoverable_and_never_recording() {
    let shared = Arc::new(Shared::new());
    let state = shared.clone();
    let (tx, rx) = mpsc::sync_channel(16);
    let join = thread::spawn(move || {
        worker_with_opener(rx, state, |_, _, _| {
            Err(CaptureError::DeviceUnavailable(
                "permission denied fixture".into(),
            ))
        })
    });
    let recorder = Recorder {
        tx,
        shared,
        join: Some(join),
    };
    for _ in 0..2 {
        assert!(matches!(
            recorder.start(None),
            Err(CaptureError::DeviceUnavailable(_))
        ));
        assert_eq!(recorder.snapshot().status, CaptureStatus::Failed);
        assert!(matches!(
            recorder.last_error(),
            Some(CaptureError::DeviceUnavailable(_))
        ));
        recorder.cancel().unwrap();
        assert_eq!(recorder.snapshot().status, CaptureStatus::Idle);
    }
}
#[test]
fn first_sample_timeout_returns_error_without_claiming_capture() {
    let shared = Arc::new(Shared::new());
    let state = shared.clone();
    let (tx, rx) = mpsc::sync_channel(16);
    let join = thread::spawn(move || {
        worker_with_opener(rx, state, |_, fence, _| {
            let (_, consumer) = RingBuffer::new(8);
            Ok(Active {
                stream: None,
                consumer,
                transport: Arc::new(Transport::default()),
                info: CaptureInfo {
                    sample_rate: 48_000,
                    channels: 1,
                    device_id: "fixture".into(),
                },
                audio: Vec::with_capacity(8),
                max_frames: 8,
                fence,
                arm_started: Instant::now() - ARM_TIMEOUT,
                first_reply: None,
                stop_reply: None,
            })
        })
    });
    let recorder = Recorder {
        tx,
        shared,
        join: Some(join),
    };
    assert_eq!(recorder.start(None), Err(CaptureError::StartTimeout));
    assert_eq!(recorder.snapshot().status, CaptureStatus::Failed);
    assert_eq!(recorder.snapshot().level, 0.0);
}
#[test]
fn cancellation_while_opener_is_pending_fences_returned_stream() {
    let shared = Arc::new(Shared::new());
    let state = shared.clone();
    let (tx, rx) = mpsc::sync_channel(16);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let join = thread::spawn(move || {
        worker_with_opener(rx, state, move |_, fence, _| {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            let (_, consumer) = RingBuffer::new(8);
            Ok(Active {
                stream: None,
                consumer,
                transport: Arc::new(Transport::default()),
                info: CaptureInfo {
                    sample_rate: 48_000,
                    channels: 1,
                    device_id: "fixture".into(),
                },
                audio: Vec::with_capacity(8),
                max_frames: 8,
                fence,
                arm_started: Instant::now(),
                first_reply: None,
                stop_reply: None,
            })
        })
    });
    let recorder = Arc::new(Recorder {
        tx,
        shared,
        join: Some(join),
    });
    let started = begin(&recorder);
    entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    let cancelling = recorder.clone();
    let cancel = thread::spawn(move || cancelling.cancel());
    let deadline = Instant::now() + Duration::from_secs(1);
    while recorder.shared.fence.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
        thread::yield_now();
    }
    assert_eq!(recorder.shared.fence.load(Ordering::Acquire), 1);
    release_tx.send(()).unwrap();
    assert_eq!(
        started.recv_timeout(Duration::from_secs(1)).unwrap(),
        Err(CaptureError::Cancelled)
    );
    cancel.join().unwrap().unwrap();
    assert_eq!(recorder.snapshot().status, CaptureStatus::Idle);
}

#[test]
fn legacy_enumeration_tokens_are_not_reinterpreted_as_persistent_ids() {
    assert!("10:Microphone:0".parse::<cpal::DeviceId>().is_err());
}
#[test]
fn stalled_native_open_bounds_start_cancel_and_drop() {
    let shared = Arc::new(Shared::new());
    let (commands, receiver) = mpsc::sync_channel(16);
    let (entered, opening) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let (finished, worker_finished) = mpsc::channel();
    let worker_shared = shared.clone();
    let join = thread::spawn(move || {
        worker_with_opener(receiver, worker_shared, move |_, _, _| {
            entered.send(()).unwrap();
            released.recv().unwrap();
            Err(CaptureError::Cancelled)
        });
        finished.send(()).unwrap();
    });
    let recorder = Arc::new(Recorder {
        tx: commands,
        shared: shared.clone(),
        join: Some(join),
    });
    let starting = recorder.clone();
    let start = thread::spawn(move || starting.start_with_timeout(None, Duration::from_millis(30)));
    opening.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(start.join().unwrap(), Err(CaptureError::StartTimeout));
    assert_eq!(recorder.snapshot().status, CaptureStatus::Failed);
    assert_eq!(recorder.last_error(), Some(CaptureError::StartTimeout));
    assert_eq!(recorder.cancel(), Err(CaptureError::CommandTimeout));
    assert!(shared.fence.load(Ordering::Acquire) >= 2);

    let dropping = Instant::now();
    drop(recorder);
    assert!(dropping.elapsed() < Duration::from_secs(1));
    release.send(()).unwrap();
    worker_finished
        .recv_timeout(Duration::from_secs(1))
        .unwrap();
}

#[test]
#[ignore = "enumerates real native devices without opening the microphone"]
fn native_stable_ids_resolve_to_the_same_input_device() {
    let devices = super::devices().unwrap();
    assert!(!devices.is_empty());
    let host = cpal::default_host();
    let mut seen = std::collections::HashSet::new();
    for (info, original) in devices {
        assert!(seen.insert(info.id.clone()));
        let parsed = info.id.parse::<cpal::DeviceId>().unwrap();
        let resolved = host.device_by_id(&parsed).unwrap();
        assert_eq!(original.id().unwrap(), resolved.id().unwrap());
        assert!(resolved.default_input_config().is_ok());
    }
}
