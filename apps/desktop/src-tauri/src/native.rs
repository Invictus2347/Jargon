//! The Objective-C functions in `native/*.m`, each declared once and wrapped in a
//! safe function. A native function that touches AppKit state without hopping to
//! the main queue itself is gated: off the main thread its wrapper does nothing
//! (and fails a debug assertion), so a misplaced call cannot race the UI. Setup
//! that must not be skipped reports the refusal instead.
use std::ffi::{c_char, c_void, CStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

mod ffi {
    use std::ffi::{c_char, c_void};
    extern "C" {
        // privacy.m
        pub fn jargon_install_privacy_observers(purge: extern "C" fn(i32));
        pub fn jargon_pick_archive() -> *mut c_char;
        pub fn jargon_pick_vault_file(saving: i32) -> *mut c_char;
        pub fn jargon_free_path(path: *mut c_char);
        pub fn jargon_microphone_permission() -> i32;
        pub fn jargon_request_microphone(
            reply: extern "C" fn(i32, *mut c_void),
            context: *mut c_void,
        );
        // library_portability.m, diagnostics.m, invocation.m, capabilities_picker.m
        pub fn jargon_pick_library_file(saving: i32, csv: i32) -> *mut c_char;
        pub fn jargon_pick_history_file() -> *mut c_char;
        pub fn jargon_pick_rewrite_file(model: i32) -> *mut c_char;
        pub fn jargon_pick_diagnostics_file() -> *mut c_char;
        pub fn jargon_pick_codex_executable() -> *mut c_char;
        pub fn jargon_pick_capability_source(project: bool) -> *mut c_char;
        // shell.m
        pub fn jargon_shell_install_observers(callback: extern "C" fn(i32));
        pub fn jargon_shell_create_panel(rgba: *const u8, length: usize) -> bool;
        pub fn jargon_shell_pill_render(kind: i32, mode: i32, text: *const c_char);
        pub fn jargon_shell_set_context_label(label: *const c_char);
        pub fn jargon_shell_update_meter(level: f64, elapsed: f64, clipping: bool);
        pub fn jargon_shell_set_panel_visible(visible: bool);
        pub fn jargon_shell_destroy_panel();
        pub fn jargon_shell_key_is_down(code: u16) -> bool;
        pub fn jargon_shell_accessibility_trusted() -> bool;
        pub fn jargon_keytap_install(
            report: extern "C" fn(i32, u16, u64, bool) -> i32,
            expire: extern "C" fn(),
            window_ms: u32,
        ) -> bool;
        pub fn jargon_keytap_remove();
        pub fn jargon_shell_capture_monitor(install: bool, callback: extern "C" fn(u16, bool));
        pub fn jargon_shell_key_label(code: u16) -> *mut c_char;
        pub fn jargon_shell_free_label(label: *mut c_char);
        pub fn jargon_shell_login_status() -> i32;
        pub fn jargon_shell_set_login(enabled: bool) -> i32;
    }
}

pub fn is_main_thread() -> bool {
    // SAFETY: pthread_main_np only reads the calling thread's identity.
    unsafe { libc::pthread_main_np() == 1 }
}

fn on_main_thread() -> bool {
    let main = is_main_thread();
    debug_assert!(main, "AppKit call off the main thread");
    main
}

/// Takes ownership of a path a picker returned (NULL when the user cancelled)
/// and frees it with the allocator that made it.
fn picked_path(raw: *mut c_char) -> Option<PathBuf> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: every picker returns either NULL or a NUL-terminated `strdup` copy
    // that the caller owns; it is read once here and freed exactly once below.
    let bytes = unsafe { CStr::from_ptr(raw) }.to_bytes().to_vec();
    // SAFETY: `raw` came from `strdup` and nothing else holds it.
    unsafe { ffi::jargon_free_path(raw) };
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

/// Calls `purge` on system sleep (1) and screen lock (2). The callback is a
/// plain function, so it outlives the observers; it runs on the posting thread.
pub fn install_privacy_observers(purge: extern "C" fn(i32)) {
    // SAFETY: a fn pointer is 'static and an `extern "C" fn` aborts instead of
    // unwinding into Objective-C; NSNotificationCenter registration is thread-safe.
    unsafe { ffi::jargon_install_privacy_observers(purge) }
}

/// Modal open panel for a speech model archive; None when cancelled.
pub fn pick_archive() -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_archive() })
}

/// Modal save (`saving`) or open panel for an encrypted settings backup.
pub fn pick_vault_file(saving: bool) -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_vault_file(i32::from(saving)) })
}

/// Modal save (`saving`) or open panel for a library export, CSV or JSON.
pub fn pick_library_file(saving: bool, csv: bool) -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_library_file(i32::from(saving), i32::from(csv)) })
}

pub fn pick_history_file() -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_history_file() })
}

/// `model` 0 picks the rewrite runtime, 1 the model weights.
pub fn pick_rewrite_file(model: i32) -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_rewrite_file(model) })
}

pub fn pick_diagnostics_file() -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_diagnostics_file() })
}

pub fn pick_codex_executable() -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_codex_executable() })
}

/// A project directory (`project`) or a capability manifest file.
pub fn pick_capability_source(project: bool) -> Option<PathBuf> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, where `runModal` must run; the native side does not
    // hop there itself, and every caller already runs inside `run_on_main_thread`.
    picked_path(unsafe { ffi::jargon_pick_capability_source(project) })
}

/// AVAuthorizationStatus for audio capture, with its native values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum MicrophoneAccess {
    NotDetermined = 0,
    Restricted = 1,
    Denied = 2,
    Authorized = 3,
}

pub fn microphone_access() -> MicrophoneAccess {
    // SAFETY: reads AVCaptureDevice's authorization status; no arguments, any thread.
    match unsafe { ffi::jargon_microphone_permission() } {
        1 => MicrophoneAccess::Restricted,
        2 => MicrophoneAccess::Denied,
        3 => MicrophoneAccess::Authorized,
        _ => MicrophoneAccess::NotDetermined,
    }
}

type MicrophoneReply = Box<dyn FnOnce(bool) + Send>;

/// Shows the system microphone prompt; `reply` runs once, on an AVFoundation
/// queue, with whether access was granted.
pub fn request_microphone(reply: impl FnOnce(bool) + Send + 'static) {
    extern "C" fn trampoline(granted: i32, context: *mut c_void) {
        // SAFETY: `context` is the box leaked below, and AVFoundation calls the
        // completion handler exactly once, so it is reclaimed exactly once.
        let reply = unsafe { Box::from_raw(context.cast::<MicrophoneReply>()) };
        reply(granted == 1);
    }
    let context: Box<MicrophoneReply> = Box::new(Box::new(reply));
    // SAFETY: the context stays valid until the trampoline reclaims it; the
    // trampoline is a 'static fn that aborts rather than unwinding.
    unsafe { ffi::jargon_request_microphone(trampoline, Box::into_raw(context).cast()) }
}

/// Registers the shell's sleep, wake, lock, session and display callbacks. A
/// second call keeps the first callback. False, with nothing installed, off the
/// main thread: these observers drive the privacy purge, so the caller must fail
/// rather than run without them.
#[must_use]
pub fn install_shell_observers(callback: extern "C" fn(i32)) -> bool {
    if !on_main_thread() {
        return false;
    }
    // SAFETY: main thread, which the native side needs for its unlocked observer
    // list and does not hop to itself; the callback is a 'static fn invoked on
    // the main queue.
    unsafe { ffi::jargon_shell_install_observers(callback) };
    true
}

/// Creates the recording panel with a 44×44 RGBA logo. The native side checks
/// for the main thread itself (false off it) and copies the pixels before
/// returning.
#[must_use]
pub fn create_panel(rgba: &[u8]) -> bool {
    // SAFETY: `rgba` is valid for `rgba.len()` bytes for the duration of the call.
    unsafe { ffi::jargon_shell_create_panel(rgba.as_ptr(), rgba.len()) }
}

pub fn render_pill(kind: i32, mode: i32, text: &CStr) {
    if on_main_thread() {
        // SAFETY: main thread, which the panel's views need and the native side
        // does not hop to; the text is copied into an NSString during the call.
        unsafe { ffi::jargon_shell_pill_render(kind, mode, text.as_ptr()) }
    }
}

pub fn set_context_label(label: &CStr) {
    if on_main_thread() {
        // SAFETY: main thread, which the panel's views need and the native side
        // does not hop to; the label is copied into an NSString during the call.
        unsafe { ffi::jargon_shell_set_context_label(label.as_ptr()) }
    }
}

pub fn update_meter(level: f64, elapsed: f64, clipping: bool) {
    if on_main_thread() {
        // SAFETY: main thread, which the panel state needs and the native side
        // does not hop to; plain values only.
        unsafe { ffi::jargon_shell_update_meter(level, elapsed, clipping) }
    }
}

pub fn set_panel_visible(visible: bool) {
    if on_main_thread() {
        // SAFETY: main thread, which the panel state needs and the native side
        // does not hop to; plain values only.
        unsafe { ffi::jargon_shell_set_panel_visible(visible) }
    }
}

pub fn destroy_panel() {
    if on_main_thread() {
        // SAFETY: main thread, which closing the panel needs and the native side
        // does not hop to; the panel and its views are released natively.
        unsafe { ffi::jargon_shell_destroy_panel() }
    }
}

/// Whether the key with this virtual key code is physically down now.
pub fn key_is_down(code: u16) -> bool {
    // SAFETY: CGEventSourceKeyState reads global key state; any thread.
    unsafe { ffi::jargon_shell_key_is_down(code) }
}

pub fn accessibility_trusted() -> bool {
    // SAFETY: AXIsProcessTrusted takes no arguments; any thread.
    unsafe { ffi::jargon_shell_accessibility_trusted() }
}

/// Installs the session event tap (replacing any earlier one). `report` runs on
/// the tap thread for every key event and returns the verdict; `expire` runs when
/// a held first key outlives `window_ms`. Returns whether the tap is live.
pub fn keytap_install(
    report: extern "C" fn(i32, u16, u64, bool) -> i32,
    expire: extern "C" fn(),
    window_ms: u32,
) -> bool {
    // SAFETY: the callbacks are 'static fns that abort rather than unwind; the
    // native side serializes install and remove on its own queue.
    unsafe { ffi::jargon_keytap_install(report, expire, window_ms) }
}

pub fn keytap_remove() {
    // SAFETY: serialized on the native keytap queue; any thread but that queue.
    unsafe { ffi::jargon_keytap_remove() }
}

/// While `install`, reports fn/Globe and Caps Lock (code, down) to `callback`
/// on the main thread; false removes the monitor.
pub fn capture_monitor(install: bool, callback: extern "C" fn(u16, bool)) {
    // SAFETY: the native side hops to the main queue itself; the callback is a
    // 'static fn that aborts rather than unwinding.
    unsafe { ffi::jargon_shell_capture_monitor(install, callback) }
}

/// The text the key types on the current layout with no modifiers.
pub fn key_label(code: u16) -> Option<String> {
    if !on_main_thread() {
        return None;
    }
    // SAFETY: main thread, which Text Input Sources requires and the native side
    // does not hop to.
    let raw = unsafe { ffi::jargon_shell_key_label(code) };
    if raw.is_null() {
        return None;
    }
    // SAFETY: a non-NULL result is a NUL-terminated `strdup` copy the caller
    // owns; it is read once, then freed exactly once by its own allocator.
    let label = unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: as above; nothing else holds `raw`.
    unsafe { ffi::jargon_shell_free_label(raw) };
    Some(label)
}

/// SMAppService status of the login item: 0 not registered, 1 enabled,
/// 2 requires approval, 3 unavailable.
pub fn login_status() -> i32 {
    // SAFETY: SMAppService status query; no arguments, any thread.
    unsafe { ffi::jargon_shell_login_status() }
}

/// Registers or unregisters the login item; the status afterwards, or -1.
pub fn set_login(enabled: bool) -> i32 {
    // SAFETY: SMAppService registration; plain value, any thread.
    unsafe { ffi::jargon_shell_set_login(enabled) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_path_is_taken_whole_and_a_cancel_is_none() {
        assert_eq!(picked_path(std::ptr::null_mut()), None);
        let source = c"/Users/example/Library/Jargon Backups/b\u{e4}ckup.jargon-vault";
        // SAFETY: strdup returns a malloc'd copy, the allocation picked_path frees.
        let raw = unsafe { libc::strdup(source.as_ptr()) };
        assert!(!raw.is_null());
        assert_eq!(
            picked_path(raw),
            Some(PathBuf::from(source.to_str().unwrap()))
        );
    }
}
