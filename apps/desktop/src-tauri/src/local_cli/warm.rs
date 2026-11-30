//! A warm, single-use spare process for a CLI that documents a streaming
//! session (today only Claude Code: `-p --input-format stream-json
//! --output-format stream-json`).
//!
//! Starting `claude` costs about a second before it reads a prompt. The pool
//! keeps one idle process ready while that CLI is the selected route, so a
//! hotkey request only pays for the model call.
//!
//! No dictation can see another one: every process answers exactly one turn and
//! is then killed, and a fresh spare is started in its place. The CLI has no
//! documented per-turn context reset in print mode, and recycling every N turns
//! would let N-1 earlier dictations sit in the next request's context, so N is 1.
//!
//! The spare is replaced when it dies, when it is older than `max_age`, or when
//! the model changes. Failures back off exponentially. The maintainer thread
//! exits and kills the spare as soon as the CLI route is no longer selected;
//! quitting calls `shutdown`.
use super::{exited, kill_group, spawn_group, CliError, Provider};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Child,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// What to keep warm. Two plans are the same process only if all fields match.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Plan {
    pub provider: Provider,
    pub model: Option<String>,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

/// One live process that answers a single turn.
pub trait Session: Send {
    fn alive(&mut self) -> bool;
    /// Sends the prompt and returns the raw `result` line the CLI printed.
    fn turn(
        &mut self,
        prompt: &str,
        timeout: Duration,
        cancel: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<String, CliError>;
    fn kill(&mut self);
}

pub trait Spawn: Send + Sync {
    fn spawn(&self, plan: &Plan) -> Result<Box<dyn Session>, CliError>;
}

#[derive(Clone, Copy)]
pub struct Config {
    /// A spare older than this is replaced even if it looks healthy.
    pub max_age: Duration,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// How often the maintainer re-checks when nothing else wakes it.
    pub poll: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_age: Duration::from_secs(20 * 60),
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            poll: Duration::from_millis(500),
        }
    }
}

struct Slot {
    session: Box<dyn Session>,
    plan: Plan,
    born: Instant,
}

#[derive(Default)]
struct Inner {
    want: Option<Plan>,
    slot: Option<Slot>,
    failures: u32,
    retry_at: Option<Instant>,
    /// Bumped whenever `want` changes, so a spawn that raced a change is dropped.
    epoch: u64,
    /// Bumped with every wake-up, so the maintainer never sleeps through one
    /// sent between its pass and its wait.
    wakes: u64,
}

pub struct Pool {
    inner: Mutex<Inner>,
    wake: Condvar,
    spawner: Arc<dyn Spawn>,
    cfg: Config,
    maintainers: AtomicU64,
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Pool {
    pub fn new(spawner: Arc<dyn Spawn>, cfg: Config) -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            wake: Condvar::new(),
            spawner,
            cfg,
            maintainers: AtomicU64::new(0),
        }
    }

    /// Chooses what to keep warm; `None` kills the spare and stops spawning.
    pub fn set_want(&self, want: Option<Plan>) {
        let mut inner = lock(&self.inner);
        if inner.want != want {
            if let Some(mut slot) = inner.slot.take() {
                slot.session.kill();
            }
            inner.failures = 0;
            inner.retry_at = None;
            inner.epoch += 1;
            inner.want = want;
        }
        inner.wakes += 1;
        self.wake.notify_all();
    }

    pub fn shutdown(&self) {
        self.set_want(None);
    }

    pub fn wanted(&self) -> Option<Plan> {
        lock(&self.inner).want.clone()
    }

    pub fn ready(&self) -> bool {
        lock(&self.inner).slot.is_some()
    }

    fn backoff(&self, failures: u32) -> Duration {
        let exp = failures.saturating_sub(1).min(16);
        self.cfg
            .backoff_base
            .saturating_mul(1u32 << exp)
            .min(self.cfg.backoff_max)
    }

    fn fail(&self, inner: &mut Inner, now: Instant) {
        inner.failures += 1;
        inner.retry_at = Some(now + self.backoff(inner.failures));
    }

    /// Hands out the spare if it matches and is healthy. The caller owns it,
    /// must run one turn at most and must call `Session::kill`; the maintainer
    /// starts the replacement.
    pub fn take(
        &self,
        provider: Provider,
        model: Option<&str>,
        now: Instant,
    ) -> Option<Box<dyn Session>> {
        let mut inner = lock(&self.inner);
        let fits = inner.slot.as_ref().is_some_and(|slot| {
            slot.plan.provider == provider
                && slot.plan.model.as_deref() == model
                && now.saturating_duration_since(slot.born) < self.cfg.max_age
        });
        let mut slot = inner.slot.take()?;
        inner.wakes += 1;
        self.wake.notify_all();
        if !fits {
            slot.session.kill();
            return None;
        }
        if !slot.session.alive() {
            slot.session.kill();
            self.fail(&mut inner, now);
            return None;
        }
        Some(slot.session)
    }

    /// A taken session finished a turn: the CLI works, so forget past failures.
    pub fn record_success(&self) {
        let mut inner = lock(&self.inner);
        inner.failures = 0;
        inner.retry_at = None;
    }

    /// A taken session died mid-turn.
    pub fn record_failure(&self, now: Instant) {
        let mut inner = lock(&self.inner);
        self.fail(&mut inner, now);
        inner.wakes += 1;
        self.wake.notify_all();
    }

    /// One maintenance pass: replace a dead or stale spare, start a missing one
    /// unless backing off. Returns how long to sleep.
    pub fn tick(&self, now: Instant) -> Duration {
        let (plan, epoch) = {
            let mut inner = lock(&self.inner);
            let Some(plan) = inner.want.clone() else {
                if let Some(mut slot) = inner.slot.take() {
                    slot.session.kill();
                }
                return self.cfg.poll;
            };
            if let Some(slot) = inner.slot.as_mut() {
                if !slot.session.alive() {
                    slot.session.kill();
                    inner.slot = None;
                    self.fail(&mut inner, now);
                } else if now.saturating_duration_since(slot.born) >= self.cfg.max_age {
                    slot.session.kill();
                    inner.slot = None;
                } else {
                    let left = self.cfg.max_age - now.saturating_duration_since(slot.born);
                    return left.min(self.cfg.poll);
                }
            }
            if let Some(at) = inner.retry_at {
                if at > now {
                    return (at - now).min(self.cfg.poll);
                }
            }
            (plan, inner.epoch)
        };
        let spawned = self.spawner.spawn(&plan);
        let mut inner = lock(&self.inner);
        let current = inner.epoch == epoch && inner.want.as_ref() == Some(&plan);
        match spawned {
            Ok(mut session) if !current => session.kill(),
            Ok(session) => {
                inner.retry_at = None;
                inner.slot = Some(Slot {
                    session,
                    plan,
                    born: now,
                });
                // Wakes `wait_ready` callers.
                inner.wakes += 1;
                self.wake.notify_all();
            }
            Err(_) if current => self.fail(&mut inner, now),
            Err(_) => {}
        }
        self.cfg.poll
    }

    /// Blocks until a spare for `provider` is ready, or `timeout` passes.
    pub fn wait_ready(&self, provider: Provider, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut inner = lock(&self.inner);
        loop {
            if inner
                .slot
                .as_ref()
                .is_some_and(|slot| slot.plan.provider == provider)
            {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            inner = match self.wake.wait_timeout(inner, left) {
                Ok((inner, _)) => inner,
                Err(poison) => poison.into_inner().0,
            };
        }
    }

    fn wakes(&self) -> u64 {
        lock(&self.inner).wakes
    }

    /// Sleeps up to `wait` unless a wake-up came after `seen` was read.
    fn park(&self, wait: Duration, seen: u64) {
        let deadline = Instant::now() + wait;
        let mut inner = lock(&self.inner);
        while inner.wakes == seen {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            inner = match self.wake.wait_timeout(inner, left) {
                Ok((inner, _)) => inner,
                Err(poison) => poison.into_inner().0,
            };
        }
    }

    /// Blocks, keeping the spare ready, until `selected` is false or another
    /// maintainer supersedes this one. Run it on its own thread.
    pub fn run_maintainer(&self, selected: &dyn Fn() -> bool) {
        let mine = self.maintainers.fetch_add(1, Ordering::AcqRel) + 1;
        loop {
            if self.maintainers.load(Ordering::Acquire) != mine {
                return;
            }
            if !selected() {
                self.set_want(None);
                return;
            }
            let seen = self.wakes();
            let wait = self.tick(Instant::now());
            self.park(wait, seen);
        }
    }
}

const MAX_LINE: u64 = 1024 * 1024;

enum Line {
    Text(String),
    Eof,
}

/// The real thing: one `claude` process speaking stream-json on stdin/stdout.
pub struct RealSpawn;

struct RealSession {
    child: Child,
    killed: bool,
    to_child: Option<mpsc::Sender<String>>,
    from_child: mpsc::Receiver<Line>,
}

impl Spawn for RealSpawn {
    fn spawn(&self, plan: &Plan) -> Result<Box<dyn Session>, CliError> {
        spawn_process(
            &plan.program,
            &plan.args,
            &plan.cwd,
            plan.provider.adapter().env,
        )
        .map(|s| Box::new(s) as _)
    }
}

fn spawn_process(
    program: &Path,
    args: &[String],
    cwd: &Path,
    env: &[(&str, &str)],
) -> Result<RealSession, CliError> {
    let mut child = spawn_group(program, args, cwd, env)?;
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        kill_group(child.id());
        let _ = child.wait();
        return Err(CliError::Io);
    };
    // The writer owns stdin; dropping the sender closes it, which ends the CLI.
    let (to_child, written) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in written {
            if stdin.write_all(line.as_bytes()).is_err() || stdin.flush().is_err() {
                break;
            }
        }
    });
    let (read_tx, from_child) = mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut text = String::new();
            let read = reader.by_ref().take(MAX_LINE).read_line(&mut text);
            match read {
                Ok(0) | Err(_) => break,
                Ok(_) if read_tx.send(Line::Text(text)).is_err() => return,
                Ok(_) => {}
            }
        }
        let _ = read_tx.send(Line::Eof);
    });
    // Nothing here is kept: the pipe is drained so the CLI never blocks on it.
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut stderr, &mut std::io::sink());
    });
    Ok(RealSession {
        child,
        killed: false,
        to_child: Some(to_child),
        from_child,
    })
}

impl Session for RealSession {
    /// Never reaps: until `kill` the zombie keeps the group id from being reissued.
    fn alive(&mut self) -> bool {
        !self.killed && !exited(self.child.id(), false)
    }

    fn turn(
        &mut self,
        prompt: &str,
        timeout: Duration,
        cancel: Option<&(dyn Fn() -> bool + Sync)>,
    ) -> Result<String, CliError> {
        let message = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": prompt},
        });
        let sender = self.to_child.as_ref().ok_or(CliError::Io)?;
        sender
            .send(format!("{message}\n"))
            .map_err(|_| CliError::Io)?;
        let started = Instant::now();
        loop {
            if cancel.is_some_and(|cancelled| cancelled()) {
                self.kill();
                return Err(CliError::Cancelled);
            }
            if started.elapsed() >= timeout {
                self.kill();
                return Err(CliError::Timeout);
            }
            match self.from_child.recv_timeout(Duration::from_millis(25)) {
                Ok(Line::Text(text)) => {
                    let is_result = serde_json::from_str::<serde_json::Value>(text.trim())
                        .is_ok_and(|value| value["type"] == "result");
                    if is_result {
                        return Ok(text);
                    }
                }
                Ok(Line::Eof) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.kill();
                    return Err(CliError::Io);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Kills the CLI and everything it started, then reaps it. Once only: the
    /// group id must not be signalled after it could have been reissued.
    fn kill(&mut self) {
        self.to_child = None;
        if !std::mem::replace(&mut self.killed, true) {
            kill_group(self.child.id());
            let _ = self.child.wait();
        }
    }
}

impl Drop for RealSession {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct Counters {
        spawned: AtomicUsize,
        killed: AtomicUsize,
    }

    struct Fake {
        counters: Arc<Counters>,
        alive: bool,
        answer: Result<String, CliError>,
        turns: usize,
    }
    impl Session for Fake {
        fn alive(&mut self) -> bool {
            self.alive
        }
        fn turn(
            &mut self,
            _prompt: &str,
            _timeout: Duration,
            _cancel: Option<&(dyn Fn() -> bool + Sync)>,
        ) -> Result<String, CliError> {
            self.turns += 1;
            assert_eq!(self.turns, 1, "a warm process answers exactly one turn");
            match &self.answer {
                Ok(text) => Ok(text.clone()),
                Err(CliError::Io) => Err(CliError::Io),
                Err(_) => Err(CliError::Malformed),
            }
        }
        fn kill(&mut self) {
            self.counters.killed.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct FakeSpawn {
        counters: Arc<Counters>,
        /// Spawn results consumed in order; empty means succeed alive.
        script: Mutex<Vec<Result<bool, CliError>>>,
    }
    impl Spawn for FakeSpawn {
        fn spawn(&self, _plan: &Plan) -> Result<Box<dyn Session>, CliError> {
            self.counters.spawned.fetch_add(1, Ordering::SeqCst);
            let next = {
                let mut script = self.script.lock().unwrap();
                if script.is_empty() {
                    Ok(true)
                } else {
                    script.remove(0)
                }
            };
            next.map(|alive| {
                Box::new(Fake {
                    counters: self.counters.clone(),
                    alive,
                    answer: Ok(r#"{"type":"result","result":"ok"}"#.into()),
                    turns: 0,
                }) as Box<dyn Session>
            })
        }
    }

    fn plan(model: Option<&str>) -> Plan {
        Plan {
            provider: Provider::Claude,
            model: model.map(str::to_owned),
            program: PathBuf::from("/x/claude"),
            args: vec!["-p".into()],
            cwd: PathBuf::from("/tmp"),
        }
    }

    fn cfg() -> Config {
        Config {
            max_age: Duration::from_secs(100),
            backoff_base: Duration::from_secs(1),
            backoff_max: Duration::from_secs(8),
            poll: Duration::from_millis(10),
        }
    }

    fn pool(script: Vec<Result<bool, CliError>>) -> (Pool, Arc<Counters>) {
        let counters = Arc::new(Counters::default());
        let spawner = Arc::new(FakeSpawn {
            counters: counters.clone(),
            script: Mutex::new(script),
        });
        (Pool::new(spawner, cfg()), counters)
    }

    #[test]
    fn the_spare_is_started_once_and_handed_out_once() {
        let (pool, counters) = pool(vec![]);
        let t0 = Instant::now();
        assert!(
            pool.take(Provider::Claude, None, t0).is_none(),
            "nothing wanted yet"
        );
        pool.set_want(Some(plan(None)));
        pool.tick(t0);
        pool.tick(t0);
        assert_eq!(
            counters.spawned.load(Ordering::SeqCst),
            1,
            "one spare, not two"
        );
        assert!(pool.ready());
        let mut session = pool.take(Provider::Claude, None, t0).expect("warm spare");
        assert!(!pool.ready(), "a taken spare is never handed out twice");
        assert!(pool.take(Provider::Claude, None, t0).is_none());
        let line = session.turn("hi", Duration::from_secs(1), None).unwrap();
        assert!(line.contains("ok"));
        session.kill();
        // The replacement is a fresh process, not the used one.
        pool.tick(t0);
        assert_eq!(counters.spawned.load(Ordering::SeqCst), 2);
        assert!(pool.ready());
    }

    #[test]
    fn a_model_change_or_other_provider_never_gets_the_wrong_spare() {
        let (pool, counters) = pool(vec![]);
        let t0 = Instant::now();
        pool.set_want(Some(plan(Some("sonnet"))));
        pool.tick(t0);
        assert!(pool.take(Provider::Claude, Some("opus"), t0).is_none());
        assert_eq!(
            counters.killed.load(Ordering::SeqCst),
            1,
            "a mismatched spare is discarded"
        );
        pool.tick(t0);
        assert!(pool.take(Provider::Grok, Some("sonnet"), t0).is_none());
        pool.tick(t0);
        pool.set_want(Some(plan(Some("opus"))));
        assert!(!pool.ready(), "changing the model drops the old process");
        pool.tick(t0);
        assert!(pool.take(Provider::Claude, Some("opus"), t0).is_some());
    }

    #[test]
    fn a_dead_spare_is_not_handed_out_and_restarts_with_backoff() {
        let (pool, counters) = pool(vec![Ok(false), Ok(false), Ok(false), Ok(false), Ok(true)]);
        let t0 = Instant::now();
        pool.set_want(Some(plan(None)));
        pool.tick(t0);
        assert!(
            pool.take(Provider::Claude, None, t0).is_none(),
            "dead on arrival"
        );
        // Failure 1: wait 1s. Failure 2: 2s. Failure 3: 4s. Then capped at 8s.
        let mut now = t0;
        let mut spawned = counters.spawned.load(Ordering::SeqCst);
        assert_eq!(spawned, 1);
        pool.tick(now);
        assert_eq!(
            counters.spawned.load(Ordering::SeqCst),
            1,
            "still backing off immediately after a failure"
        );
        now += Duration::from_millis(1100);
        pool.tick(now);
        spawned = counters.spawned.load(Ordering::SeqCst);
        assert_eq!(spawned, 2);
        pool.tick(now); // sees the second spare dead: failure 2 -> 2s
        now += Duration::from_millis(1500);
        pool.tick(now);
        assert_eq!(
            counters.spawned.load(Ordering::SeqCst),
            2,
            "second backoff is longer"
        );
        now += Duration::from_millis(600);
        pool.tick(now);
        assert_eq!(counters.spawned.load(Ordering::SeqCst), 3);
        assert_eq!(pool.backoff(1), Duration::from_secs(1));
        assert_eq!(pool.backoff(2), Duration::from_secs(2));
        assert_eq!(pool.backoff(3), Duration::from_secs(4));
        assert_eq!(pool.backoff(10), Duration::from_secs(8), "capped");
    }

    #[test]
    fn spawn_errors_back_off_and_a_good_turn_resets_the_count() {
        let (pool, counters) = pool(vec![Err(CliError::NotFound), Ok(true)]);
        let t0 = Instant::now();
        pool.set_want(Some(plan(None)));
        pool.tick(t0);
        assert!(!pool.ready());
        pool.tick(t0);
        assert_eq!(
            counters.spawned.load(Ordering::SeqCst),
            1,
            "no hot loop after an error"
        );
        let later = t0 + Duration::from_millis(1200);
        pool.tick(later);
        assert!(pool.ready());
        pool.record_failure(later);
        pool.record_success();
        assert_eq!(lock(&pool.inner).failures, 0);
    }

    #[test]
    fn an_old_spare_is_replaced_not_served() {
        let (pool, counters) = pool(vec![]);
        let t0 = Instant::now();
        pool.set_want(Some(plan(None)));
        pool.tick(t0);
        let stale = t0 + Duration::from_secs(101);
        assert!(
            pool.take(Provider::Claude, None, stale).is_none(),
            "an expired spare is not used"
        );
        assert_eq!(counters.killed.load(Ordering::SeqCst), 1);
        pool.tick(stale);
        assert!(
            pool.take(Provider::Claude, None, stale).is_some(),
            "a fresh one replaced it"
        );
        // The maintainer also swaps a stale idle spare without any request.
        pool.tick(stale);
        pool.tick(stale + Duration::from_secs(101));
        assert_eq!(counters.spawned.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_wake_up_sent_between_a_pass_and_the_wait_is_not_slept_through() {
        let (pool, _) = pool(vec![]);
        // What the maintainer does: note the wake-ups, run a pass, then wait.
        let seen = pool.wakes();
        pool.tick(Instant::now());
        // The stop lands after the pass and before the wait.
        pool.set_want(None);
        let (done, finished) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                pool.park(Duration::from_secs(3600), seen);
                done.send(()).unwrap();
            });
            let woke = finished.recv_timeout(Duration::from_secs(5)).is_ok();
            // Wakes a wait that missed it, so a failure ends instead of hanging.
            pool.set_want(None);
            assert!(woke, "the wait slept through an earlier wake-up");
        });
    }

    #[test]
    fn waiting_for_a_spare_returns_once_the_maintainer_starts_it() {
        let (pool, _) = pool(vec![]);
        assert!(!pool.wait_ready(Provider::Claude, Duration::ZERO));
        pool.set_want(Some(plan(None)));
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| pool.wait_ready(Provider::Claude, Duration::from_secs(5)));
            pool.tick(Instant::now());
            assert!(waiter.join().unwrap());
        });
        assert!(
            !pool.wait_ready(Provider::Codex, Duration::ZERO),
            "another tool's spare"
        );
    }

    #[test]
    fn deselecting_or_quitting_kills_the_spare_and_stops_spawning() {
        let (pool, counters) = pool(vec![]);
        let t0 = Instant::now();
        pool.set_want(Some(plan(None)));
        pool.tick(t0);
        pool.shutdown();
        assert!(!pool.ready());
        assert_eq!(counters.killed.load(Ordering::SeqCst), 1);
        pool.tick(t0);
        assert_eq!(
            counters.spawned.load(Ordering::SeqCst),
            1,
            "nothing is wanted, nothing spawns"
        );
        assert!(pool.take(Provider::Claude, None, t0).is_none());
    }

    #[test]
    fn the_maintainer_exits_and_cleans_up_when_the_route_changes() {
        let counters = Arc::new(Counters::default());
        let spawner = Arc::new(FakeSpawn {
            counters: counters.clone(),
            script: Mutex::new(vec![]),
        });
        let pool = Arc::new(Pool::new(spawner, cfg()));
        pool.set_want(Some(plan(None)));
        let selected = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let thread = {
            let (pool, selected) = (pool.clone(), selected.clone());
            std::thread::spawn(move || pool.run_maintainer(&|| selected.load(Ordering::SeqCst)))
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pool.ready() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(pool.ready(), "the maintainer starts the spare");
        selected.store(false, Ordering::SeqCst);
        thread.join().unwrap();
        assert!(!pool.ready() && pool.wanted().is_none());
    }

    fn script_process(body: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("jargon-warm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (path, dir)
    }

    #[test]
    fn a_real_process_speaks_stream_json_and_ignores_events_before_the_result() {
        let (path, dir) = script_process(
            r#"echo '{"type":"system","subtype":"hook_started"}'
read line
echo '{"type":"system","subtype":"init"}'
echo '{"type":"result","is_error":false,"result":"pong"}'"#,
        );
        let mut session = spawn_process(&path, &[], &dir, &[]).unwrap();
        assert!(session.alive());
        let line = session.turn("ping", Duration::from_secs(5), None).unwrap();
        assert!(line.contains("pong"));
        session.kill();
        assert!(!session.alive());
    }

    #[test]
    fn a_real_process_that_dies_mid_turn_or_hangs_is_reported_and_killed() {
        let (dead, dir) = script_process("read line; exit 1");
        let mut session = spawn_process(&dead, &[], &dir, &[]).unwrap();
        assert_eq!(
            session.turn("x", Duration::from_secs(5), None),
            Err(CliError::Io)
        );
        let (hung, dir) = script_process("read line; sleep 30");
        let mut session = spawn_process(&hung, &[], &dir, &[]).unwrap();
        let started = Instant::now();
        assert_eq!(
            session.turn("x", Duration::from_millis(300), None),
            Err(CliError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        let (hung, dir) = script_process("read line; sleep 30");
        let mut session = spawn_process(&hung, &[], &dir, &[]).unwrap();
        let cancelled = || true;
        assert_eq!(
            session.turn("x", Duration::from_secs(30), Some(&cancelled)),
            Err(CliError::Cancelled)
        );
        assert!(spawn_process(&dir.join("missing"), &[], &dir, &[]).is_err());
    }

    #[test]
    fn killing_a_warm_process_kills_what_it_started() {
        let pid_file =
            std::env::temp_dir().join(format!("jargon-warm-{}.pid", uuid::Uuid::new_v4()));
        let (cli, dir) = script_process(&format!(
            "sleep 120 &\necho $! > '{}'\nread line; sleep 30",
            pid_file.display()
        ));
        let mut session = spawn_process(&cli, &[], &dir, &[]).unwrap();
        let cancelled = || pid_file.exists();
        assert_eq!(
            session.turn("x", Duration::from_secs(30), Some(&cancelled)),
            Err(CliError::Cancelled)
        );
        let helper: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        // SAFETY: signal 0 only checks that the process exists.
        while unsafe { libc::kill(helper, 0) } == 0 {
            if Instant::now() >= deadline {
                // SAFETY: as above; this cleans up after the failing assertion.
                unsafe { libc::kill(helper, libc::SIGKILL) };
                panic!("the helper outlived the warm process");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
