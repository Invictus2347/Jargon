//! The session authority: all dictation state the runtime owns, the one lock
//! that guards it, and the worker count that keeps maintenance from racing a
//! session.
use super::{
    composition, contextual, insertion, invocation, model_availability, ocr, preparation, reply,
    screenshot, selection, window_context, Runtime,
};
use jargon_capture::AudioBuffer;
use jargon_domain::dictation::{fault, DictationCoordinator, DictationFault, DictationKey};
use jargon_mappings::{CodePhraseResult, FrozenLibrary, ResolveOptions, ResolveResult};
use jargon_speech::CancellationToken;
use std::{
    sync::{Arc, LockResult, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// How long a caller waits for short background work (device discovery, cancel
/// or dismiss cleanup) to finish before it is told to try again. That work is
/// bounded well below this, so in practice the caller just proceeds.
pub(super) const SETTLE: Duration = Duration::from_millis(1500);
/// Bound for a superseded rewrite's worker to observe its cancellation.
pub(super) const SUPERSEDE_SETTLE: Duration = Duration::from_secs(8);

pub(super) struct RetainedAudio {
    pub(super) key: DictationKey,
    pub(super) audio: Arc<AudioBuffer>,
    pub(super) expires: Instant,
}

/// The one lock around [`Authority`]. Only this module takes it: everything
/// else goes through [`Runtime::authority`], which fails closed on a poisoned
/// lock, or [`Runtime::try_authority`].
pub(super) struct AuthorityLock(Mutex<Authority>);

impl AuthorityLock {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Authority::new()))
    }
    fn lock(&self) -> LockResult<MutexGuard<'_, Authority>> {
        self.0.lock()
    }
}

pub(super) struct Authority {
    pub(super) coordinator: DictationCoordinator,
    pub(super) workers: usize,
    pub(super) cancellation: CancellationToken,
    pub(super) model_cancellation: CancellationToken,
    pub(super) model_busy: bool,
    pub(super) retry: Option<RetainedAudio>,
    pub(super) audio_deadline: Option<(DictationKey, Instant)>,
    pub(super) mappings: Option<Arc<FrozenLibrary>>,
    pub(super) mapping_options: ResolveOptions,
    pub(super) mapping_domain: Option<String>,
    pub(super) mapping_result: Option<ResolveResult>,
    pub(super) code_phrase: Option<CodePhraseResult>,
    pub(super) recognition: Option<jargon_domain::recognition_controls::FrozenRecognitionSession>,
    pub(super) cleanup: Option<jargon_domain::recognition_controls::CleanupProposal>,
    pub(super) selection: selection::SelectionHost,
    pub(super) window: window_context::WindowHost,
    pub(super) preparation: preparation::PreparationHost,
    pub(super) invocation: invocation::InvocationHost,
    pub(super) contextual: contextual::ContextualHost,
    pub(super) entry: jargon_domain::session_entry::SessionEntry,
    pub(super) reply: reply::ReplyHost,
    pub(super) image: screenshot::ScreenshotHost,
    pub(super) ocr: ocr::OcrHost,
    pub(super) model_failure: Option<model_availability::ModelOperationalFault>,
    pub(super) output: insertion::OutputState,
    pub(super) composition: composition::CompositionState,
    /// The draft the latest recording replaced, kept for "Copy last transcript".
    pub(super) last_transcript: Option<(String, Instant)>,
}

impl Authority {
    pub(super) fn new() -> Self {
        Self {
            coordinator: DictationCoordinator::new(),
            workers: 0,
            cancellation: CancellationToken::new(),
            model_cancellation: CancellationToken::new(),
            model_busy: false,
            retry: None,
            audio_deadline: None,
            mappings: None,
            mapping_options: ResolveOptions::default(),
            mapping_domain: None,
            mapping_result: None,
            code_phrase: None,
            recognition: None,
            cleanup: None,
            selection: selection::SelectionHost::default(),
            window: window_context::WindowHost::default(),
            preparation: preparation::PreparationHost::default(),
            invocation: invocation::InvocationHost::default(),
            contextual: contextual::ContextualHost::default(),
            entry: jargon_domain::session_entry::SessionEntry::default(),
            reply: reply::ReplyHost::default(),
            image: screenshot::ScreenshotHost::default(),
            ocr: ocr::OcrHost::default(),
            model_failure: None,
            output: insertion::OutputState::default(),
            composition: composition::CompositionState::default(),
            last_transcript: None,
        }
    }

    pub(super) fn session_preferences(
        &self,
        key: &DictationKey,
        preferences: &jargon_vault::Preferences,
    ) -> jargon_vault::Preferences {
        self.entry
            .preferences(key, &self.contextual.preferences(key, preferences))
    }

    /// Before a new recording replaces a parked draft: keep that draft's text for
    /// the tray and end everything else that belonged to it. True if one was kept.
    pub(super) fn keep_superseded_draft(&mut self) -> bool {
        let Some(text) = self.coordinator.superseded_text() else {
            return false;
        };
        self.last_transcript = Some((text, Instant::now()));
        self.cancellation.cancel();
        self.audio_deadline = None;
        self.output.clear();
        self.composition.clear();
        true
    }

    /// Whether a rewrite of the parked draft is running.
    pub(super) fn rewrite_in_flight(&self) -> bool {
        !self.coordinator.is_busy() && self.composition.cancel.is_some()
    }

    /// Cancels an in-flight rewrite of the parked draft so a new recording can
    /// start. True when a rewrite was superseded; its draft text is kept.
    pub(super) fn supersede_rewrite(&mut self) -> bool {
        if !self.rewrite_in_flight() {
            return false;
        }
        // The cancelled rewrite settles on its own; it must not claim the pill
        // or deliver once a new session owns them.
        self.composition.auto = None;
        self.composition.clear();
        self.keep_superseded_draft()
    }

    pub(super) fn invalidate_screenshot(&mut self) {
        self.invocation.revoke();
        self.image.invalidate();
        self.ocr.invalidate();
    }

    pub(super) fn invalidate_reply(&mut self) {
        const CHANGED: &str =
            "Reply context changed. Explicitly refresh the source and stance before composing.";
        if let Some(key) = self.coordinator.snapshot().session {
            if self.reply.state.requested_for(&key) {
                self.reply.state.fail(&key, CHANGED.into());
            }
        }
    }
}

/// The session authority could not be locked because a thread panicked while
/// holding it. Callers fail closed with "Session unavailable.".
#[derive(Debug)]
pub(super) struct SessionUnavailable;

impl std::fmt::Display for SessionUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session unavailable.")
    }
}

impl std::error::Error for SessionUnavailable {}

impl From<SessionUnavailable> for String {
    fn from(error: SessionUnavailable) -> Self {
        error.to_string()
    }
}

impl From<SessionUnavailable> for DictationFault {
    fn from(error: SessionUnavailable) -> Self {
        fault("unavailable", &error.to_string())
    }
}

/// One unit of `Authority::workers`. Dropping it is the only way the count goes
/// down, so no early return, `?` or panic on any path can leave the runtime
/// permanently "busy".
pub(super) struct WorkerGuard(Runtime);

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        self.0.finish_worker();
    }
}

/// A worker that also owns the speech-model "busy" flag.
pub(super) struct ModelGuard(Runtime);

impl Drop for ModelGuard {
    fn drop(&mut self) {
        self.0.finish_model();
    }
}

pub(crate) struct RuntimeReservation(pub(super) Runtime, pub(super) u32);

impl RuntimeReservation {
    pub(crate) fn generation(&self) -> u32 {
        self.1
    }
}

impl Drop for RuntimeReservation {
    fn drop(&mut self) {
        self.0.finish_worker();
    }
}

impl Runtime {
    /// Locks the session authority.
    ///
    /// The lock-poisoning rule for this crate: a poisoned lock means a thread
    /// panicked mid-update, so the state behind it may no longer hold its own
    /// invariants. Session, consent, capture and output state is therefore never
    /// handed out again: this returns [`SessionUnavailable`] and the caller fails
    /// closed. Only state for which any value is safe recovers the guard with
    /// `into_inner`: the worker count (see `release_lock`), which must always be
    /// able to go down, and the shell's presentation state, which the next
    /// snapshot redraws.
    pub(super) fn authority(&self) -> Result<MutexGuard<'_, Authority>, SessionUnavailable> {
        self.authority.lock().map_err(|_| SessionUnavailable)
    }

    /// The authority if it is free right now; None while another thread holds it
    /// or once it is poisoned.
    pub(super) fn try_authority(&self) -> Option<MutexGuard<'_, Authority>> {
        self.authority.0.try_lock().ok()
    }

    /// Poisons the authority lock, as a thread that panics mid-update would.
    #[cfg(test)]
    pub(super) fn poison_authority(&self) {
        let poisoner = self.clone();
        let _ = std::thread::spawn(move || {
            let _held = poisoner.authority.lock();
            panic!("poison the authority lock");
        })
        .join();
    }

    /// The authority for releasing a worker, poisoned or not, so a panic can
    /// never strand the count.
    fn release_lock(&self) -> MutexGuard<'_, Authority> {
        self.authority
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Exclusive access for a settings or library change. Refused only while a
    /// recording or transcription is genuinely in flight (or a speech model is
    /// downloading). Short background work is waited out instead, so a save that
    /// coincides with, say, the microphone list refreshing still goes through.
    pub(crate) fn reserve_maintenance(&self) -> Result<RuntimeReservation, String> {
        const BUSY: &str = "Finish or cancel the active operation first.";
        let mut a = self.authority()?;
        if a.coordinator.is_busy() || a.model_busy {
            return Err(BUSY.into());
        }
        a = self.settle(a, SETTLE);
        if a.workers > 0 || a.coordinator.is_busy() {
            return Err(BUSY.into());
        }
        a.workers += 1;
        Ok(RuntimeReservation(
            self.clone(),
            a.coordinator.snapshot().generation,
        ))
    }

    /// Counts one background worker; the returned guard releases it on drop.
    pub(super) fn hold(&self, a: &mut Authority) -> WorkerGuard {
        a.workers += 1;
        WorkerGuard(self.clone())
    }

    /// Counts one speech-model operation; the returned guard releases it and the
    /// "busy" flag on drop.
    pub(super) fn hold_model(&self, a: &mut Authority) -> ModelGuard {
        a.model_busy = true;
        a.workers += 1;
        ModelGuard(self.clone())
    }

    /// Waits, for at most `bound`, until no background worker remains. Never
    /// waits on the main thread: workers hop to it, so that could only stall.
    pub(super) fn settle<'a>(
        &self,
        mut a: MutexGuard<'a, Authority>,
        bound: Duration,
    ) -> MutexGuard<'a, Authority> {
        if jargon_domain::native::is_main_thread() {
            return a;
        }
        let deadline = Instant::now() + bound;
        while a.workers > 0 {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            a = match self.settled.wait_timeout(a, left) {
                Ok((guard, _)) => guard,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        a
    }

    /// The mutex remains held across the durable commit, so privacy invalidation
    /// linearizes either before this operation (rejected) or after it (completed).
    pub(crate) fn commit_maintenance<T>(
        &self,
        generation: u32,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let authority = self.authority()?;
        authority
            .coordinator
            .commit_if_generation(generation, operation)
    }

    pub(crate) fn commit_registry_change<T>(
        &self,
        generation: u32,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let mut a = self.authority()?;
        if a.coordinator.snapshot().generation != generation {
            return Err("Session changed.".into());
        }
        a.invocation.revoke();
        a.coordinator.commit_if_generation(generation, operation)
    }

    fn finish_model(&self) {
        let mut a = self.release_lock();
        a.model_busy = false;
        a.workers = a.workers.saturating_sub(1);
        drop(a);
        self.settled.notify_all();
    }

    /// Reached only through a guard's drop (`WorkerGuard`, `RuntimeReservation`).
    fn finish_worker(&self) {
        let mut a = self.release_lock();
        a.workers = a.workers.saturating_sub(1);
        drop(a);
        self.settled.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::bundled;
    use jargon_capture::CaptureStatus;

    fn runtime() -> (Runtime, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        // The model stores reject any path that is not already canonical.
        let path = std::fs::canonicalize(root.path()).unwrap();
        let runtime = Runtime::with_rewrite_root(
            path.join("speech"),
            path.join("rewriting"),
            Arc::new(crate::chatgpt::ChatgptState::default()),
        )
        .unwrap();
        (runtime, root)
    }
    fn workers(rt: &Runtime) -> usize {
        rt.authority.lock().unwrap().workers
    }
    /// Holds one worker the way microphone discovery, cancel and dismiss cleanup do.
    fn background_work(rt: &Runtime, lasting: Duration) -> std::thread::JoinHandle<()> {
        let worker = rt.hold(&mut rt.authority.lock().unwrap());
        std::thread::spawn(move || {
            let _worker = worker;
            std::thread::sleep(lasting);
        })
    }

    /// A settings save that coincides with background work, such as the
    /// microphone list refreshing as the window takes focus, waits it out.
    #[test]
    fn settings_save_waits_out_background_work_instead_of_being_refused() {
        let (rt, _root) = runtime();
        let discovery = background_work(&rt, Duration::from_millis(200));
        let reservation = rt.reserve_maintenance();
        assert!(
            reservation.is_ok(),
            "a save must not fail because devices were being listed"
        );
        discovery.join().unwrap();
        drop(reservation);
        assert_eq!(workers(&rt), 0);
    }

    #[test]
    fn a_worker_cannot_leak_through_a_panic_or_an_early_return() {
        let (rt, _root) = runtime();
        let worker = rt.hold(&mut rt.authority.lock().unwrap());
        let panicked = std::thread::spawn(move || {
            let _worker = worker;
            panic!("worker died mid-operation");
        })
        .join();
        assert!(panicked.is_err());
        fn refused(rt: &Runtime) -> Result<(), String> {
            let _worker = rt.hold(&mut rt.authority.lock().unwrap());
            Err("refused".into())
        }
        let early = refused(&rt);
        assert!(early.is_err());
        assert_eq!(workers(&rt), 0);
        // Even a poisoned authority lock must not strand the count.
        let worker = rt.hold(&mut rt.authority.lock().unwrap());
        let poisoner = rt.clone();
        let _ = std::thread::spawn(move || {
            let _held = poisoner.authority.lock().unwrap();
            panic!("poison the authority lock");
        })
        .join();
        drop(worker);
        assert_eq!(
            rt.authority
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .workers,
            0
        );
    }

    /// Only a recording or transcription in flight blocks a save, the refusal is
    /// immediate, and it clears by itself however that session ends.
    #[test]
    fn saves_are_refused_only_while_dictation_is_in_flight() {
        let (rt, _root) = runtime();
        let begin = |rt: &Runtime| {
            let mut a = rt.authority.lock().unwrap();
            let key = a.coordinator.begin("s".into(), "parakeet".into()).unwrap();
            a.coordinator.loading(&key);
            a.coordinator.arming(&key);
            key
        };
        // Cancelled during arming.
        let key = begin(&rt);
        let asked = Instant::now();
        assert!(rt.reserve_maintenance().is_err());
        assert!(asked.elapsed() < Duration::from_millis(500), "no waiting");
        rt.authority
            .lock()
            .unwrap()
            .coordinator
            .cancel(&key)
            .unwrap();
        assert!(rt.reserve_maintenance().is_ok(), "after cancel");
        // Failed while recording.
        let key = begin(&rt);
        {
            let mut a = rt.authority.lock().unwrap();
            a.coordinator.recording(&key);
            assert!(a
                .coordinator
                .fail(&key, fault("capture_failed", "unplugged")));
        }
        assert!(rt.reserve_maintenance().is_ok(), "after failure");
        // Transcribed, draft parked in Ready, then dismissed.
        let key = begin(&rt);
        {
            let mut a = rt.authority.lock().unwrap();
            a.coordinator.recording(&key);
            a.coordinator.stop(&key).unwrap();
        }
        assert!(rt.reserve_maintenance().is_err(), "transcribing");
        assert!(rt
            .authority
            .lock()
            .unwrap()
            .coordinator
            .complete(&key, "words".into()));
        assert!(rt.reserve_maintenance().is_ok(), "ready");
        rt.authority.lock().unwrap().coordinator.dismiss().unwrap();
        assert!(rt.reserve_maintenance().is_ok(), "idle");
        assert_eq!(workers(&rt), 0);
    }

    /// Parks a transcribed draft in Ready and starts a stand-in rewrite: a
    /// worker that runs until its composition cancel fires, like a provider
    /// request does.
    fn rewriting(rt: &Runtime) -> (jargon_sync::CancellationToken, std::thread::JoinHandle<()>) {
        let mut a = rt.authority.lock().unwrap();
        let key = a.coordinator.begin("s".into(), "parakeet".into()).unwrap();
        a.coordinator.loading(&key);
        a.coordinator.arming(&key);
        a.coordinator.recording(&key);
        a.coordinator.stop(&key).unwrap();
        assert!(a.coordinator.complete(&key, "first take".into()));
        let cancel = jargon_sync::CancellationToken::new();
        a.composition.cancel = Some(cancel.clone());
        let worker = rt.hold(&mut a);
        let watched = cancel.clone();
        let task = std::thread::spawn(move || {
            let _worker = worker;
            let started = Instant::now();
            while !watched.is_cancelled() && started.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        (cancel, task)
    }

    /// Pressing the shortcut during an in-flight rewrite supersedes it: the
    /// rewrite is cancelled, its worker winds down inside the start's settle
    /// bound, and the plain transcript stays copyable from the tray.
    #[test]
    fn a_press_during_a_rewrite_supersedes_it_instead_of_reporting_busy() {
        let (rt, _root) = runtime();
        let (cancel, task) = rewriting(&rt);
        let mut a = rt.authority.lock().unwrap();
        assert!(a.supersede_rewrite());
        assert!(cancel.is_cancelled());
        assert!(a.composition.auto.is_none());
        assert_eq!(
            a.last_transcript.as_ref().map(|(text, _)| text.as_str()),
            Some("first take")
        );
        let asked = Instant::now();
        let mut a = rt.settle(a, SETTLE);
        assert_eq!(a.workers, 0, "the start proceeds instead of failing busy");
        assert!(asked.elapsed() < SETTLE);
        assert!(a.coordinator.begin("t".into(), "parakeet".into()).is_ok());
        drop(a);
        task.join().unwrap();
    }

    /// Recording or transcription in flight is never superseded, and with no
    /// rewrite running there is nothing to cancel.
    #[test]
    fn only_a_rewrite_is_superseded() {
        let (rt, _root) = runtime();
        let mut a = rt.authority.lock().unwrap();
        assert!(!a.supersede_rewrite(), "idle: nothing in flight");
        let key = a.coordinator.begin("s".into(), "parakeet".into()).unwrap();
        a.coordinator.loading(&key);
        a.coordinator.arming(&key);
        a.coordinator.recording(&key);
        let cancel = jargon_sync::CancellationToken::new();
        a.composition.cancel = Some(cancel.clone());
        assert!(!a.supersede_rewrite(), "recording");
        a.coordinator.stop(&key).unwrap();
        assert!(!a.supersede_rewrite(), "transcribing");
        assert!(!cancel.is_cancelled());
    }

    /// A press right after launch waits out the warm load that holds the speech
    /// service, bounded, and still stops at once on cancellation.
    #[test]
    fn speech_load_waits_out_a_concurrent_load() {
        use jargon_speech::SpeechError;
        let cancel = CancellationToken::new();
        let mut calls = 0;
        let loaded = bundled::wait_while_busy(&cancel, Instant::now() + SETTLE, || {
            calls += 1;
            if calls < 3 {
                Err(SpeechError::Busy)
            } else {
                Ok(())
            }
        });
        assert!(loaded.is_ok());
        assert_eq!(calls, 3);
        let past = Instant::now();
        assert!(matches!(
            bundled::wait_while_busy(&cancel, past, || Err(SpeechError::Busy)),
            Err(SpeechError::Busy)
        ));
        cancel.cancel();
        let mut calls = 0;
        assert!(matches!(
            bundled::wait_while_busy(&cancel, Instant::now() + SETTLE, || {
                calls += 1;
                Err(SpeechError::Busy)
            }),
            Err(SpeechError::Busy)
        ));
        assert_eq!(calls, 1);
    }

    /// Waiting is bounded: work that really is long-running still gets the
    /// refusal, and the next attempt succeeds once it is done.
    #[test]
    fn waiting_for_background_work_is_bounded() {
        let (rt, _root) = runtime();
        let long = background_work(&rt, SETTLE + Duration::from_millis(600));
        let asked = Instant::now();
        assert!(rt.reserve_maintenance().is_err());
        assert!(asked.elapsed() >= SETTLE);
        assert!(asked.elapsed() < SETTLE + Duration::from_millis(500));
        long.join().unwrap();
        assert!(rt.reserve_maintenance().is_ok());
    }

    /// Cancelling releases the microphone and the worker count within a bound,
    /// whether or not capture ever started.
    #[test]
    fn cancel_cleanup_releases_the_recorder_and_the_count_promptly() {
        let (rt, _root) = runtime();
        let worker = rt.hold(&mut rt.authority.lock().unwrap());
        let cleanup = rt.clone();
        let started = Instant::now();
        std::thread::spawn(move || {
            let _worker = worker;
            cleanup.insertion.purge();
            let _ = cleanup.recorder.cancel();
        })
        .join()
        .unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(workers(&rt), 0);
        assert_eq!(rt.recorder.snapshot().status, CaptureStatus::Idle);
    }

    /// A press with a draft parked starts a new dictation; the draft the user
    /// had (edits included) must survive that, and nothing else is ever kept.
    #[test]
    fn a_draft_replaced_by_a_new_recording_is_kept_for_the_tray() {
        let (rt, _root) = runtime();
        assert!(rt.copy_last_transcript().is_err(), "nothing kept yet");
        let mut a = rt.authority.lock().unwrap();
        assert!(!a.keep_superseded_draft(), "idle: nothing to keep");
        let key = a.coordinator.begin("s".into(), "parakeet".into()).unwrap();
        assert!(!a.keep_superseded_draft(), "in flight: nothing to keep");
        a.coordinator.loading(&key);
        a.coordinator.arming(&key);
        a.coordinator.recording(&key);
        a.coordinator.stop(&key).unwrap();
        assert!(a.coordinator.complete(&key, "the first draft".into()));
        a.coordinator
            .edit(&key, "the first draft, edited".into())
            .unwrap();
        let old = a.cancellation.clone();
        assert!(a.keep_superseded_draft());
        assert!(old.is_cancelled(), "work for the old draft is stopped");
        let next = a.coordinator.begin("next".into(), "parakeet".into());
        assert!(next.is_ok(), "the new recording is not refused");
        assert_eq!(
            a.last_transcript.as_ref().map(|(text, _)| text.as_str()),
            Some("the first draft, edited")
        );
    }
}
