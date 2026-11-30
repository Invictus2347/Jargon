//! Content-free development diagnostics. No files, user text, IDs or extra IPC.
//! Reporting is capped; exhausted/unavailable diagnostics never prevent a purge.
use std::io::Write;
use std::sync::{
    atomic::{AtomicU32, Ordering},
    OnceLock,
};
use std::time::Instant;
#[cfg(all(target_os = "macos", debug_assertions, not(test)))]
extern "C" {
    fn jargon_log_privacy_diagnostic(record: *const std::ffi::c_char);
}
const MAX_REPORTS: u32 = 128;
static REPORTS: AtomicU32 = AtomicU32::new(0);
static START: OnceLock<Instant> = OnceLock::new();
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PurgeCause {
    DirectSleep,
    DirectLock,
    DirectUnknown,
    ShellSleep,
    ShellSessionInactive,
    ShellLock,
    ShellScreenParameters,
    WindowCloseRequested,
    TrayQuit,
    ExitRequested,
    Exit,
}
impl PurgeCause {
    fn label(self) -> &'static str {
        match self {
            Self::DirectSleep => "direct_sleep",
            Self::DirectLock => "direct_lock",
            Self::DirectUnknown => "direct_unknown",
            Self::ShellSleep => "shell_sleep",
            Self::ShellSessionInactive => "shell_session_inactive",
            Self::ShellLock => "shell_lock",
            Self::ShellScreenParameters => "shell_screen_parameters",
            Self::WindowCloseRequested => "window_close_requested",
            Self::TrayQuit => "tray_quit",
            Self::ExitRequested => "exit_requested",
            Self::Exit => "exit",
        }
    }
    pub fn direct(event: i32) -> Self {
        match event {
            1 => Self::DirectSleep,
            2 => Self::DirectLock,
            _ => Self::DirectUnknown,
        }
    }
    pub fn shell(event: i32) -> Option<Self> {
        match event {
            1 => Some(Self::ShellSleep),
            7 => Some(Self::ShellSessionInactive),
            8 => Some(Self::ShellLock),
            3 => Some(Self::ShellScreenParameters),
            _ => None,
        }
    }
}
fn reserve(counter: &AtomicU32) -> Option<u32> {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            (n < MAX_REPORTS).then_some(n + 1)
        })
        .ok()
        .map(|n| n + 1)
}
fn record(
    sequence: u32,
    elapsed_ms: u128,
    cause: PurgeCause,
    generations: Option<(u32, u32, bool)>,
) -> String {
    let (before, after, event) = match generations {
        Some((a, b, e)) => (a.to_string(), b.to_string(), e.to_string()),
        None => ("null".into(), "null".into(), "null".into()),
    };
    format!("{{\"event\":\"jargon_privacy_purge\",\"sequence\":{sequence},\"elapsed_ms\":{elapsed_ms},\"cause\":\"{}\",\"practice_generation_before\":{before},\"practice_generation_after\":{after},\"practice_event_emitted\":{event}}}",cause.label())
}
pub struct PurgeTrace {
    sequence: Option<u32>,
    elapsed_ms: u128,
    cause: PurgeCause,
}
impl PurgeTrace {
    pub fn begin(cause: PurgeCause) -> Self {
        let sequence = if cfg!(debug_assertions) {
            reserve(&REPORTS)
        } else {
            None
        };
        let elapsed_ms = if sequence.is_some() {
            START.get_or_init(Instant::now).elapsed().as_millis()
        } else {
            0
        };
        Self {
            sequence,
            elapsed_ms,
            cause,
        }
    }
    /// Called after existing authority lock is released; reports only numeric state.
    pub fn finish(self, generations: Option<(u32, u32, bool)>) {
        if let Some(sequence) = self.sequence {
            let line = record(sequence, self.elapsed_ms, self.cause, generations);
            // The mirror receives only this fixed allowlisted record, never a caller string.
            // Native tests exercise formatting/bounds without writing to the system log.
            #[cfg(all(target_os = "macos", debug_assertions, not(test)))]
            if let Ok(c_line) = std::ffi::CString::new(line.as_bytes()) {
                // SAFETY: `c_line` is a NUL-terminated C string alive for the call.
                unsafe {
                    jargon_log_privacy_diagnostic(c_line.as_ptr());
                }
            }
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_build_mode_gates_reporting() {
        let trace = PurgeTrace::begin(PurgeCause::TrayQuit);
        assert_eq!(trace.sequence.is_some(), cfg!(debug_assertions));
    }
    #[test]
    fn exact_sources_remain_distinct() {
        assert_eq!(PurgeCause::direct(1), PurgeCause::DirectSleep);
        assert_eq!(PurgeCause::direct(2), PurgeCause::DirectLock);
        for (code, cause) in [
            (1, PurgeCause::ShellSleep),
            (7, PurgeCause::ShellSessionInactive),
            (8, PurgeCause::ShellLock),
            (3, PurgeCause::ShellScreenParameters),
        ] {
            assert_eq!(PurgeCause::shell(code), Some(cause));
        }
        for code in [0, 2, 4, 5, 6, 9] {
            assert_eq!(PurgeCause::shell(code), None);
        }
    }
    #[test]
    fn reporting_is_bounded_and_authority_independent() {
        let counter = AtomicU32::new(0);
        let mut effects = 0;
        for i in 1..=256 {
            let report = reserve(&counter);
            effects += 1;
            assert_eq!(report, if i <= MAX_REPORTS { Some(i) } else { None });
        }
        assert_eq!(effects, 256);
        assert_eq!(counter.load(Ordering::Relaxed), MAX_REPORTS);
    }
    #[test]
    fn exact_allowlist_has_no_content_or_identity_fields() {
        assert_eq!(record(1,2,PurgeCause::ShellScreenParameters,Some((11,12,true))),"{\"event\":\"jargon_privacy_purge\",\"sequence\":1,\"elapsed_ms\":2,\"cause\":\"shell_screen_parameters\",\"practice_generation_before\":11,\"practice_generation_after\":12,\"practice_event_emitted\":true}");
        assert!(record(2, 3, PurgeCause::DirectLock, None)
            .contains("\"practice_generation_before\":null"));
    }
}
