//! Content-free pipeline timing spans for debug and development builds.
//!
//! A span is one of a closed set of names plus a duration in milliseconds and the
//! offset from the key-down that started the session. There is no string, id, path,
//! transcript or provider payload in a record, so nothing here can leak content.
//! Release builds compile every entry point to a no-op (`ENABLED` is a constant),
//! and the in-memory ring is bounded. Records go to stderr as one JSON line each,
//! so a `tauri dev` run shows the whole key-down to inserted timeline.
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Spans only exist where debug assertions do: debug and dev diagnostics only.
pub const ENABLED: bool = cfg!(debug_assertions);
const RING: usize = 512;
const MAX_LINES: u32 = 20_000;

/// The closed set of stages. The label is the only text a record can carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// Hotkey down until the recorder reports it is capturing audio.
    KeyDownToMicOpen,
    /// Everything the start path does before the microphone thread is spawned.
    StartPrepare,
    /// Settings, vault and permission work on the microphone thread, before `Recorder::start`.
    MicPrepare,
    /// `Recorder::start` itself (device open and stream start).
    RecorderStart,
    /// Speech model load (worker spawn, model read, first-run warm-up).
    ModelLoad,
    /// Hotkey release until the transcript is ready.
    ReleaseToAsrDone,
    /// Recorder stop and sample hand-off after release.
    RecorderStop,
    /// Resampling the take to 16 kHz.
    AsrResample,
    /// Worker round trip: encode, inference, decode.
    AsrInfer,
    /// Mapping or code-phrase resolution of the transcript.
    Resolve,
    /// The whole context capture of a Command (Accessibility, then screenshot), which runs
    /// beside the recording since key-down.
    ContextCapture,
    /// Reading the selection or window text through Accessibility.
    ContextAx,
    /// Capturing and encoding the window screenshot.
    ContextScreenshot,
    /// Assembling the model request from the transcript, settings and frozen context.
    RequestBuild,
    /// Compiling that request into the provider wire body (policy, budget, PNG validation).
    RequestPrepare,
    /// Warm-up request that opens the provider connection on key-down.
    NetPrewarm,
    /// Dispatch until the response headers arrive (connect when cold, TLS, upload, first byte).
    NetTtfb,
    /// Response headers until the body is complete.
    NetBody,
    /// The whole provider dispatch: request build hand-off to a validated reply.
    LlmDispatch,
    /// Delivery of the final text into the target (pasteboard and key chord).
    Insertion,
    /// Release until the text is in the target app.
    ReleaseToInserted,
}
impl Span {
    pub const fn label(self) -> &'static str {
        match self {
            Self::KeyDownToMicOpen => "keydown_to_mic_open",
            Self::StartPrepare => "start_prepare",
            Self::MicPrepare => "mic_prepare",
            Self::RecorderStart => "recorder_start",
            Self::ModelLoad => "model_load",
            Self::ReleaseToAsrDone => "release_to_asr_done",
            Self::RecorderStop => "recorder_stop",
            Self::AsrResample => "asr_resample",
            Self::AsrInfer => "asr_infer",
            Self::Resolve => "resolve",
            Self::ContextCapture => "context_capture",
            Self::ContextAx => "context_ax",
            Self::ContextScreenshot => "context_screenshot",
            Self::RequestBuild => "request_build",
            Self::RequestPrepare => "request_prepare",
            Self::NetPrewarm => "net_prewarm",
            Self::NetTtfb => "net_ttfb",
            Self::NetBody => "net_body",
            Self::LlmDispatch => "llm_dispatch",
            Self::Insertion => "insertion",
            Self::ReleaseToInserted => "release_to_inserted",
        }
    }
}

/// One recorded span, as kept in the in-memory ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Record {
    pub span: Span,
    /// Duration of the span in milliseconds.
    pub ms: f64,
    /// Milliseconds from the session's key-down to the end of this span.
    pub at_ms: f64,
}

struct State {
    session: Option<Instant>,
    release: Option<Instant>,
    lines: u32,
    ring: Vec<Record>,
}
fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(State {
            session: None,
            release: None,
            lines: 0,
            ring: Vec::new(),
        })
    })
}
fn millis(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// Marks the key-down that starts a session. Spans report their offset from it.
pub fn begin_session() -> Instant {
    let now = Instant::now();
    if ENABLED {
        if let Ok(mut s) = state().lock() {
            s.session = Some(now);
            s.release = None;
        }
    }
    now
}
/// The key-down of the session in progress, if one was marked.
pub fn session_start() -> Option<Instant> {
    if !ENABLED {
        return None;
    }
    state().lock().ok().and_then(|s| s.session)
}
/// Marks the release (stop) of the session in progress and returns its instant.
pub fn mark_release() -> Instant {
    let now = Instant::now();
    if ENABLED {
        if let Ok(mut s) = state().lock() {
            s.release = Some(now);
        }
    }
    now
}
/// The release of the session in progress, if one was marked.
pub fn release_start() -> Option<Instant> {
    if !ENABLED {
        return None;
    }
    state().lock().ok().and_then(|s| s.release)
}

/// Records `span` as having started at `started` and ended now.
pub fn record(span: Span, started: Instant) {
    if ENABLED {
        record_duration(span, started.elapsed());
    }
}
/// Records a span of a known duration that ended now.
pub fn record_duration(span: Span, duration: Duration) {
    if !ENABLED {
        return;
    }
    let now = Instant::now();
    let Ok(mut s) = state().lock() else {
        return;
    };
    let at_ms = s
        .session
        .map_or(0.0, |start| millis(now.saturating_duration_since(start)));
    let record = Record {
        span,
        ms: millis(duration),
        at_ms,
    };
    if s.ring.len() >= RING {
        s.ring.remove(0);
    }
    s.ring.push(record);
    if s.lines < MAX_LINES {
        s.lines += 1;
        let line = format!(
            "{{\"event\":\"jargon_latency\",\"span\":\"{}\",\"ms\":{:.1},\"at_ms\":{:.1}}}",
            span.label(),
            record.ms,
            record.at_ms
        );
        drop(s);
        use std::io::Write;
        let _ = writeln!(std::io::stderr().lock(), "{line}");
    }
}
/// A span that records itself when dropped.
pub struct Timer {
    span: Span,
    started: Instant,
}
pub fn timer(span: Span) -> Timer {
    Timer {
        span,
        started: Instant::now(),
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        record(self.span, self.started);
    }
}
/// The spans recorded so far (newest last), for tests and in-process reports.
pub fn snapshot() -> Vec<Record> {
    if !ENABLED {
        return Vec::new();
    }
    state().lock().map(|s| s.ring.clone()).unwrap_or_default()
}
/// Test hook: forget every record and anchor.
pub fn reset() {
    if let Ok(mut s) = state().lock() {
        s.session = None;
        s.release = None;
        s.ring.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // The state is process-global: the tests take turns.
    static TURN: Mutex<()> = Mutex::new(());
    #[test]
    fn spans_carry_only_fixed_labels_and_offsets_from_key_down() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        reset();
        let t0 = begin_session();
        std::thread::sleep(Duration::from_millis(5));
        record(Span::StartPrepare, t0);
        {
            let _timer = timer(Span::ModelLoad);
        }
        let released = mark_release();
        record(Span::ReleaseToAsrDone, released);
        if !ENABLED {
            assert!(snapshot().is_empty());
            return;
        }
        let records = snapshot();
        assert_eq!(records.len(), 3);
        assert_eq!(records[0].span, Span::StartPrepare);
        assert!(records[0].ms >= 5.0);
        assert!(records[0].at_ms >= records[0].ms - 1.0);
        assert_eq!(records[1].span.label(), "model_load");
        assert!(release_start().is_some());
        assert!(session_start().is_some());
        for span in [
            Span::KeyDownToMicOpen,
            Span::ReleaseToInserted,
            Span::NetTtfb,
        ] {
            assert!(span
                .label()
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '_'));
        }
    }
    #[test]
    fn the_ring_is_bounded() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        if !ENABLED {
            return;
        }
        for _ in 0..(RING + 50) {
            record_duration(Span::Resolve, Duration::from_millis(1));
        }
        assert!(snapshot().len() <= RING);
    }
}
