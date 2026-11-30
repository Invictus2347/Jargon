//! The shell worker thread: one loop that hands each command to its handler,
//! then runs the timed checks (pill deadline, recorder timeout, lost key-ups,
//! Accessibility revocation and retry) and dispatches the resulting action.
use super::bindings::{parse_cancel, EntryRegistrations, TapSlots, TRIGGERS};
use super::menu::{menu_action, MenuItems, MenuSync, MenuView};
use super::platform::{
    accessibility_trusted, key_matcher, panel_visibility, physical_down, physical_key_down,
    render_pill,
};
use super::reducer::{
    accept_snapshot, active, external_action, tap_edge, trigger_for, valid_meter, EntryReducer,
    EntryTrigger,
};
use super::{open_settings_on_main_thread, Command, Shell, ShellAction, ShellStatus};
use crate::chord;
use crate::pill::{Delivery, Pill, PillMode, PillView};
use jargon_domain::dictation::{CaptureMeter, DictationKey, DictationPhase};
use jargon_vault::Preferences;
use std::{
    cell::RefCell,
    sync::{atomic::Ordering, mpsc, Arc},
    time::{Duration, Instant},
};
use tauri::Manager;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

mod config;
mod registration;

pub(super) const CAPTURE_LIMIT: Duration = Duration::from_secs(30);
/// While a key is held the worker re-checks it often enough to catch a lost key-up.
pub(super) const HELD_WAKE: Duration = Duration::from_millis(80);
/// With nothing timed pending the worker only needs a command to wake it; this is
/// a safety net, not a poll.
pub(super) const IDLE_WAKE: Duration = Duration::from_secs(1);
/// A hold shorter than this is not checked against the physical key yet.
const LOST_KEY_UP_AFTER: Duration = Duration::from_millis(200);
/// How often a live key tap re-checks that Accessibility is still allowed.
const TRUST_CHECK: Duration = Duration::from_secs(1);
/// How long a tap shortcut waiting for Accessibility waits between attempts.
const ACCESSIBILITY_RETRY: Duration = Duration::from_secs(2);

/// How long the worker may sleep: until its nearest deadline (pill hide, capture
/// release, Accessibility retry), sooner while a key is held.
pub(super) fn wake_after(now: Instant, held: bool, deadlines: &[Option<Instant>]) -> Duration {
    deadlines.iter().flatten().fold(
        if held { HELD_WAKE } else { IDLE_WAKE },
        |wait, deadline| wait.min(deadline.saturating_duration_since(now)),
    )
}

/// What the loop does after a command.
enum Handled {
    /// The worker shut down.
    Stop,
    /// The command was stale or not allowed now; the timed checks wait for the next wake.
    Ignored,
    /// Run the timed checks, then dispatch the action, if any.
    Done(Option<ShellAction>),
}

/// Everything the shell worker thread owns: the live bindings, the key reducers
/// and what the panel and tray last showed.
pub(super) struct Worker {
    shell: Shell,
    menu: MenuItems,
    prefs: Preferences,
    /// Carbon hotkeys by entry; a slot the key tap watches stays None.
    shortcut: Option<Shortcut>,
    contextual: Option<Shortcut>,
    modes: [Option<Shortcut>; 2],
    /// Registered only while a session is active.
    cancel: Option<Shortcut>,
    cancel_down: bool,
    /// Shortcuts the key tap watches, by slot; that slot's Carbon key stays None.
    taps: TapSlots,
    /// Whether each slot's last tap press started something a cancel may discard.
    tap_started: [bool; 4],
    entries: RefCell<EntryRegistrations>,
    /// A tap shortcut is waiting for Accessibility (or a tap macOS refused).
    accessibility_retry: bool,
    last_trust_check: Instant,
    next_retry: Instant,
    keys: EntryReducer,
    held_since: Option<Instant>,
    /// Set while the settings recorder listens; the keys come back at this deadline.
    capture_until: Option<Instant>,
    phase: DictationPhase,
    /// (generation, event sequence) of the last accepted snapshot.
    sequence: (u32, u32),
    /// Snapshots below this generation predate a privacy reset and are dropped.
    minimum_generation: u64,
    session: Option<DictationKey>,
    meter_sequence: f64,
    pill: Pill,
    menu_sync: MenuSync,
}

impl Worker {
    /// Registers the saved shortcuts and publishes the first status.
    pub(super) fn start(shell: Shell, menu: MenuItems, initial: Preferences) -> Self {
        let mut worker = Self {
            shell,
            menu,
            prefs: initial.clone(),
            shortcut: None,
            contextual: None,
            modes: [None, None],
            cancel: None,
            cancel_down: false,
            taps: Default::default(),
            tap_started: [false; 4],
            entries: RefCell::new(EntryRegistrations::default()),
            accessibility_retry: false,
            last_trust_check: Instant::now(),
            next_retry: Instant::now(),
            keys: EntryReducer::new(initial.shortcut_behavior),
            held_since: None,
            capture_until: None,
            phase: DictationPhase::Idle,
            sequence: (0, 0),
            minimum_generation: 0,
            session: None,
            meter_sequence: -1.0,
            pill: Pill::default(),
            menu_sync: MenuSync::default(),
        };
        if let Err(error) = worker.apply_config(&initial, false) {
            // Only the dictation key can fail here: apply_config registers Plain,
            // Prompt and Command best-effort, and a tap shortcut never fails it.
            worker.shell.status_mut().shortcut_error = Some(error);
        }
        worker.accessibility_retry = worker.activate_taps();
        worker.shell.publish_status();
        worker
    }

    pub(super) fn run(mut self, rx: mpsc::Receiver<Command>) {
        loop {
            self.end_expired_capture();
            let action = match rx.recv_timeout(self.wake()) {
                Ok(command) => match self.handle(command) {
                    Handled::Stop => break,
                    Handled::Ignored => continue,
                    Handled::Done(action) => action,
                },
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.shutdown();
                    break;
                }
            };
            if let Some(action) = self.timed_work(action) {
                (self.shell.shared.callbacks.on_action)(action);
            }
        }
    }

    fn handle(&mut self, command: Command) -> Handled {
        match command {
            Command::Capture(on) => self.capture(on),
            Command::ContextLabel(label, binding, epoch) => {
                self.context_label(label, binding, epoch)
            }
            Command::Shutdown => {
                self.shutdown();
                Handled::Stop
            }
            Command::Configure(next, reply) => self.configure(&next, reply),
            Command::Update(phase, generation, event_sequence, session, error) => {
                self.update(phase, (generation, event_sequence), session, error)
            }
            Command::Meter => {
                if let Some(meter) = self.shell.shared.meter.take() {
                    self.meter(meter);
                }
                Handled::Done(None)
            }
            Command::Hotkey(id, state) => self.hotkey(id, state),
            Command::Key(slot, edge) => self.key(slot, edge),
            Command::External(verb) => Handled::Done(if self.suspended() {
                None
            } else {
                external_action(verb, &self.phase)
            }),
            Command::Menu(id) => Handled::Done(self.menu_item(&id)),
            Command::Reset => {
                self.reset();
                Handled::Done(None)
            }
            Command::Resume => {
                self.release_keys();
                Handled::Done(None)
            }
            Command::JargonAvailable(available) => {
                self.shell.status_mut().jargon_available = available;
                self.shell.publish_status();
                Handled::Done(None)
            }
            Command::LastTranscript(available) => {
                let _ = self.menu.set_last_transcript(available);
                Handled::Done(None)
            }
            Command::SessionMode(generation, mode) => {
                self.session_mode(generation, mode);
                Handled::Done(None)
            }
            Command::Delivered(delivery) => {
                self.delivered(delivery);
                Handled::Done(None)
            }
            Command::Screenshot(screenshot) => {
                self.screenshot(screenshot);
                Handled::Done(None)
            }
        }
    }

    fn suspended(&self) -> bool {
        self.shell.shared.suspended.load(Ordering::Acquire)
    }

    fn panel_epoch(&self) -> u64 {
        self.shell.shared.panel_epoch.load(Ordering::Acquire)
    }

    fn wake(&self) -> Duration {
        wake_after(
            Instant::now(),
            self.held_since.is_some(),
            &[
                self.pill.deadline(),
                self.capture_until,
                // The retry is suspended while the recorder listens; a past
                // retry deadline must not turn that wait into a busy loop.
                (self.accessibility_retry && self.capture_until.is_none())
                    .then_some(self.next_retry),
            ],
        )
    }

    fn activate_taps(&self) -> bool {
        self.shell.activate_taps(&self.taps, &self.entries)
    }

    /// The recorder stopped listening (or never reported back): restore the
    /// Carbon keys it released, stop the fn/Caps Lock reports, re-install the tap.
    fn restore_after_capture(&mut self) {
        self.capture_hotkeys(false);
        self.shell.capture_monitor(false);
        self.accessibility_retry = self.activate_taps();
    }

    /// The recorder always self-restores after CAPTURE_LIMIT even if the page
    /// never reports that it stopped.
    fn end_expired_capture(&mut self) {
        if self
            .capture_until
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.capture_until = None;
            self.restore_after_capture();
            self.shell.publish_status();
        }
    }

    /// Forgets every key that was down, so nothing held before is released into
    /// a new session.
    fn release_keys(&mut self) {
        self.keys.reset();
        self.tap_started = [false; 4];
        key_matcher().reset();
        self.held_since = None;
    }

    fn capture(&mut self, on: bool) -> Handled {
        if on == self.capture_until.is_some() {
            return Handled::Ignored;
        }
        self.capture_until = on.then(|| Instant::now() + CAPTURE_LIMIT);
        // Carbon keys go through the ownership ledger. The recorder sees
        // every key itself while it listens; the native side adds
        // fn/Globe and Caps Lock, which it cannot.
        if on {
            self.keys = EntryReducer::new(self.prefs.shortcut_behavior);
            self.held_since = None;
            self.tap_started = [false; 4];
            key_matcher().reset();
            self.capture_hotkeys(true);
            self.shell.capture_monitor(true);
            self.shell.key_tap(false);
        } else {
            self.restore_after_capture();
        }
        self.shell.publish_status();
        Handled::Done(None)
    }

    fn context_label(
        &mut self,
        label: Option<String>,
        binding: Option<DictationKey>,
        epoch: u64,
    ) -> Handled {
        if epoch != self.panel_epoch() || self.suspended() {
            return Handled::Ignored;
        }
        if binding.as_ref().is_some_and(|key| {
            u64::from(key.generation) < self.minimum_generation || key.generation < self.sequence.0
        }) {
            return Handled::Ignored;
        }
        {
            let mut status = self.shell.status_mut();
            status.contextual_session = if label.is_some() { binding } else { None };
            status.contextual_label = label.clone();
        }
        self.shell.render_context_label(label, epoch);
        self.shell.publish_status();
        Handled::Done(None)
    }

    fn shutdown(&mut self) {
        self.shell.key_tap(false);
        self.shell.capture_monitor(false);
        let live = self.entries.borrow().live.clone();
        for key in live {
            let _ = self.shell.unregister_entry(&self.entries, key);
        }
        self.release_cancel_key();
        panel_visibility(&self.shell.shared.app, false);
    }

    fn configure(
        &mut self,
        next: &Preferences,
        reply: mpsc::Sender<Result<ShellStatus, String>>,
    ) -> Handled {
        if self.capture_until.take().is_some() {
            // The atomic switch must see only successfully restored bindings.
            self.restore_after_capture();
        }
        if active(&self.phase) {
            let _ = reply.send(Err(
                "Finish or cancel dictation before changing shortcuts.".into()
            ));
            return Handled::Ignored;
        }
        let result = self.apply_config(next, true);
        if result.is_ok() {
            self.keys = EntryReducer::new(self.prefs.shortcut_behavior);
            self.held_since = None;
            self.tap_started = [false; 4];
        }
        // A tap shortcut waiting for Accessibility is saved and shown
        // as not active with its reason, never refused.
        self.accessibility_retry = self.activate_taps();
        let _ = reply.send(result.map(|_| self.shell.status()));
        self.shell.publish_status();
        Handled::Done(None)
    }

    fn update(
        &mut self,
        phase: DictationPhase,
        sequence: (u32, u32),
        session: Option<DictationKey>,
        error: Option<(String, String)>,
    ) -> Handled {
        if !accept_snapshot(sequence, self.sequence, self.minimum_generation) {
            return Handled::Ignored;
        }
        self.sequence = sequence;
        if self.session != session || phase != DictationPhase::Recording {
            self.meter_sequence = -1.0;
        }
        self.session = session;
        self.phase = phase;
        if matches!(
            self.phase,
            DictationPhase::Idle | DictationPhase::Cancelled | DictationPhase::Failed
        ) {
            self.clear_finished_context(sequence.0);
        }
        self.keys.observe(&self.phase);
        let before = self.pill.view().clone();
        self.pill.phase(
            &self.phase,
            error
                .as_ref()
                .map(|(code, message)| (code.as_str(), message.as_str())),
            Instant::now(),
        );
        if *self.pill.view() != before {
            render_pill(&self.shell.shared.app, &self.pill);
        }
        // The screenshot item is offered only for a rewriter that takes images.
        let images = self
            .shell
            .shared
            .app
            .try_state::<crate::runtime::Runtime>()
            .is_some_and(|runtime| runtime.accepts_images());
        // Each menu call is a blocking hop to the main thread. Snapshots
        // arrive many times per phase, so only a real change is applied.
        if let Some(view) = self.menu_sync.next(MenuView::of(&self.phase, images)) {
            self.menu.show(view);
        }
        self.sync_cancel_key();
        self.shell.publish_status();
        Handled::Done(None)
    }

    /// A finished session drops its context label, unless the label already
    /// belongs to a newer session.
    fn clear_finished_context(&mut self, generation: u32) {
        let clear = {
            let mut status = self.shell.status_mut();
            let clear = status
                .contextual_session
                .as_ref()
                .is_none_or(|bound| bound.generation <= generation);
            if clear {
                status.contextual_label = None;
                status.contextual_session = None;
            }
            clear
        };
        if clear {
            self.shell.render_context_label(None, self.panel_epoch());
            self.shell.publish_status();
        }
    }

    /// The cancel shortcut is registered only while a session is active.
    fn sync_cancel_key(&mut self) {
        if !active(&self.phase) {
            self.release_cancel_key();
            return;
        }
        if self.cancel.is_some() {
            return;
        }
        let registered =
            parse_cancel(&self.prefs).and_then(|key| self.shell.register(key).map(|_| key));
        let error = match registered {
            Ok(key) => {
                self.cancel = Some(key);
                self.cancel_down = false;
                None
            }
            Err(error) => Some(error),
        };
        self.shell.status_mut().cancel_shortcut_error = error;
    }

    fn release_cancel_key(&mut self) {
        if let Some(key) = self.cancel.take() {
            let _ = self.shell.shared.app.global_shortcut().unregister(key);
        }
    }

    fn meter(&mut self, meter: CaptureMeter) {
        if !valid_meter(
            &meter,
            &self.phase,
            self.session.as_ref(),
            self.meter_sequence,
        ) || self.suspended()
        {
            return;
        }
        self.meter_sequence = meter.sequence;
        let level = f64::from(meter.level.clamp(0.0, 1.0));
        let elapsed = meter.elapsed_ms.max(0.0);
        let epoch = self.panel_epoch();
        let shared = Arc::clone(&self.shell.shared);
        let _ = self.shell.shared.app.run_on_main_thread(move || {
            if shared.panel_epoch.load(Ordering::Acquire) != epoch
                || shared.suspended.load(Ordering::Acquire)
            {
                return;
            }
            #[cfg(target_os = "macos")]
            jargon_domain::native::update_meter(level, elapsed, meter.clipping);
            #[cfg(not(target_os = "macos"))]
            let _ = (level, elapsed, meter.clipping);
        });
    }

    fn hotkey(&mut self, id: u32, state: ShortcutState) -> Handled {
        if self.suspended() || self.capture_until.is_some() {
            return Handled::Ignored;
        }
        let pressed = state == ShortcutState::Pressed;
        // Command shares the dictation keys' reducer: in Hold its
        // release ends the session, in Toggle a second press does,
        // and Escape (below) cancels it like any other recording.
        if let Some(trigger) = trigger_for(id, self.shortcut, self.contextual, self.modes) {
            let action = self.keys.event(trigger, pressed, &self.phase);
            if self.keys.reducer.down {
                self.held_since.get_or_insert_with(Instant::now);
            } else {
                self.held_since = None;
            }
            return Handled::Done(action);
        }
        let mut action = None;
        if self.cancel.is_some_and(|key| key.id() == id) {
            if pressed {
                if !self.cancel_down && active(&self.phase) {
                    action = Some(ShellAction::Cancel);
                    self.keys.cancel();
                }
                self.cancel_down = true;
            } else {
                self.cancel_down = false;
            }
        }
        Handled::Done(action)
    }

    fn key(&mut self, slot: usize, edge: chord::Edge) -> Handled {
        if self.suspended() || self.capture_until.is_some() {
            return Handled::Ignored;
        }
        if !self.taps.get(slot).is_some_and(Option::is_some) {
            return Handled::Done(None);
        }
        Handled::Done(self.tap_edge(slot, edge))
    }

    fn tap_edge(&mut self, slot: usize, edge: chord::Edge) -> Option<ShellAction> {
        tap_edge(
            &mut self.keys,
            &mut self.tap_started,
            &mut self.held_since,
            TRIGGERS[slot],
            edge,
            &self.phase,
        )
    }

    fn menu_item(&mut self, id: &str) -> Option<ShellAction> {
        let ready = self.phase == DictationPhase::Ready && !self.suspended();
        match id {
            "shell-contextual" if !self.suspended() => {
                if active(&self.phase) {
                    panel_visibility(&self.shell.shared.app, true);
                } else if self.phase == DictationPhase::Ready {
                    open_settings_on_main_thread(&self.shell.shared.app);
                } else {
                    return Some(ShellAction::ContextualStart);
                }
                None
            }
            "shell-stop" if self.phase == DictationPhase::Recording => Some(ShellAction::Stop),
            "shell-cancel" if active(&self.phase) => Some(ShellAction::Cancel),
            "shell-record" if !self.suspended() => {
                let action = menu_action(&self.phase);
                if self.phase == DictationPhase::Ready {
                    open_settings_on_main_thread(&self.shell.shared.app);
                }
                action
            }
            "shell-destination" if ready => Some(ShellAction::ChooseDestination),
            "shell-window" if ready => Some(ShellAction::IncludeWindow),
            "shell-window-refresh" if ready => Some(ShellAction::RefreshWindow),
            "shell-ocr" if ready => Some(ShellAction::Ocr),
            "shell-screenshot" if ready => Some(ShellAction::Screenshot),
            "shell-reply-selection" if ready => Some(ShellAction::ReplySelection),
            "shell-selection" if ready => Some(ShellAction::IncludeSelection),
            "shell-settings" => {
                open_settings_on_main_thread(&self.shell.shared.app);
                None
            }
            "shell-copy-last" => {
                if let Some(runtime) = self.shell.shared.app.try_state::<crate::runtime::Runtime>()
                {
                    if let Err(error) = runtime.copy_last_transcript() {
                        runtime.report_error(&self.shell.shared.app, &error.message);
                    }
                }
                None
            }
            "shell-quit" => {
                self.shell.hide_and_reset();
                Some(ShellAction::Quit)
            }
            _ => None,
        }
    }

    /// A privacy reset: every later snapshot of the old generation is dropped and
    /// the panel, tray and keys return to their idle state.
    fn reset(&mut self) {
        self.minimum_generation = self.minimum_generation.max(u64::from(self.sequence.0) + 1);
        self.release_keys();
        {
            let mut status = self.shell.status_mut();
            status.contextual_label = None;
            status.contextual_session = None;
        }
        self.shell.render_context_label(None, self.panel_epoch());
        self.shell.publish_status();
        self.phase = DictationPhase::Idle;
        self.menu.disable();
        // Everything above was forced off; the next snapshot re-applies its view.
        self.menu_sync.forget();
        self.session = None;
        self.meter_sequence = -1.0;
        self.pill.reset();
        render_pill(&self.shell.shared.app, &self.pill);
        self.release_cancel_key();
        panel_visibility(&self.shell.shared.app, false);
    }

    fn session_mode(&mut self, generation: u32, mode: PillMode) {
        if generation < self.sequence.0 || u64::from(generation) < self.minimum_generation {
            return;
        }
        let changed = self.pill.mode() != mode;
        self.pill.set_mode(mode);
        // A visible pill that learns its mode late is recolored.
        if changed && self.pill.view() != &PillView::Hidden {
            render_pill(&self.shell.shared.app, &self.pill);
        }
    }

    fn delivered(&mut self, delivery: Delivery) {
        if !self.suspended() {
            self.pill.delivered(delivery, Instant::now());
            render_pill(&self.shell.shared.app, &self.pill);
        }
    }

    fn screenshot(&mut self, screenshot: bool) {
        self.pill.set_screenshot(screenshot);
        if self.pill.view() != &PillView::Hidden && !self.suspended() {
            render_pill(&self.shell.shared.app, &self.pill);
        }
    }

    /// The work due on every wake, after the command (if any) was handled. The
    /// command's own action wins over one these checks produce.
    fn timed_work(&mut self, action: Option<ShellAction>) -> Option<ShellAction> {
        if self.pill.tick(Instant::now()) {
            render_pill(&self.shell.shared.app, &self.pill);
        }
        let action = self.release_lost_hold(action);
        let resynced = self.resync_taps();
        let action = action.or(resynced);
        let revoked = self.end_revoked_taps();
        self.retry_accessibility();
        action.or(revoked)
    }

    /// A lost key-up event cannot leave a hold capture latched indefinitely.
    fn release_lost_hold(&mut self, action: Option<ShellAction>) -> Option<ShellAction> {
        let held_key = match self.keys.owner {
            Some(EntryTrigger::Selected) => self.shortcut,
            Some(EntryTrigger::Plain) => self.modes[0],
            Some(EntryTrigger::Prompt) => self.modes[1],
            Some(EntryTrigger::Command) => self.contextual,
            None => None,
        };
        let (Some(since), Some(shortcut)) = (self.held_since, held_key) else {
            return action;
        };
        if since.elapsed() < LOST_KEY_UP_AFTER || physical_down(shortcut.key) {
            return action;
        }
        self.held_since = None;
        action.or_else(|| self.keys.release_owner(&self.phase))
    }

    /// A lost key-up the tap never saw (Caps Lock reports none at all)
    /// cannot leave a tap shortcut latched or a key counted as down.
    fn resync_taps(&mut self) -> Option<ShellAction> {
        if !self.taps.iter().any(Option::is_some) || self.capture_until.is_some() {
            return None;
        }
        let edges = {
            let mut matcher = key_matcher();
            if matcher.has_state() {
                matcher.resync(physical_key_down, Instant::now())
            } else {
                vec![]
            }
        };
        self.apply_edges(edges)
    }

    /// Every edge goes through the reducer; the first action it produces is kept.
    fn apply_edges(&mut self, edges: Vec<(usize, chord::Edge)>) -> Option<ShellAction> {
        let mut action = None;
        for (slot, edge) in edges {
            let next = self.tap_edge(slot, edge);
            action = action.or(next);
        }
        action
    }

    /// Accessibility revoked while the tap is live: end what is held,
    /// remove the tap and show each tap shortcut as not active, with why.
    fn end_revoked_taps(&mut self) -> Option<ShellAction> {
        if !self.shell.shared.tap_live.load(Ordering::Acquire)
            || self.last_trust_check.elapsed() < TRUST_CHECK
        {
            return None;
        }
        self.last_trust_check = Instant::now();
        if accessibility_trusted() {
            return None;
        }
        let edges = key_matcher().release_all();
        let action = self.apply_edges(edges);
        self.accessibility_retry = self.activate_taps();
        self.next_retry = Instant::now() + ACCESSIBILITY_RETRY;
        self.shell.publish_status();
        action
    }

    /// Accessibility granted after launch: bring the saved tap shortcuts to
    /// life. This only installs the tap; it never registers or releases a
    /// Carbon key, so an uncertain native release is never retried here.
    fn retry_accessibility(&mut self) {
        if !shortcut_retry_due(
            self.accessibility_retry,
            self.capture_until,
            self.next_retry,
            Instant::now(),
        ) {
            return;
        }
        self.next_retry = Instant::now() + ACCESSIBILITY_RETRY;
        self.accessibility_retry = self.activate_taps();
        if !self.accessibility_retry {
            self.shell.publish_status();
        }
    }
}

pub(super) fn shortcut_retry_due(
    pending: bool,
    capture_until: Option<Instant>,
    next_retry: Instant,
    now: Instant,
) -> bool {
    pending && capture_until.is_none() && now >= next_retry
}
