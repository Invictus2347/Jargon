//! Native read of the focused window's accessibility tree for [`crate::window_context`].
use crate::context_source::BrokerRead;
use crate::window_context::{NativeWindow, WindowResult, WindowSourcePolicy};
pub(crate) fn capture_window(
    policy: &WindowSourcePolicy,
    current: &dyn Fn() -> bool,
    _: BrokerRead,
) -> WindowResult<NativeWindow> {
    #[cfg(target_os = "macos")]
    {
        mac::capture_window(policy, current)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (policy, current);
        Err(crate::window_context::WindowError::Unavailable)
    }
}
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_void};
    #[repr(C)]
    #[allow(dead_code)]
    struct WindowInfo {
        text: *mut c_char,
        reason: i32,
        source_app: [u8; 128],
        document_label: [u8; 1025],
        start: u32,
        length: u32,
        truncated: bool,
        has_bounds: bool,
        bounds: [f64; 4],
        source_digest: [u8; 65],
    }
    extern "C" {
        fn jargon_context_window_capture(
            guard: extern "C" fn(*mut c_void) -> bool,
            admit: extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char) -> bool,
            context: *mut c_void,
            output: *mut WindowInfo,
        );
        fn jargon_window_release_string(text: *mut c_char);
    }
    fn decode(bytes: &[u8]) -> String {
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }
    struct WindowGuard<'a> {
        policy: &'a crate::window_context::WindowSourcePolicy,
        current: &'a dyn Fn() -> bool,
    }
    extern "C" fn window_current(context: *mut c_void) -> bool {
        if context.is_null() {
            return false;
        }
        // SAFETY: `context` is the `WindowGuard` that `capture_window` passes to
        // `jargon_context_window_capture`; it lives on that caller's stack, which stays blocked
        // in the call for as long as the native side may invoke this callback.
        let guard = unsafe { &*(context as *const WindowGuard<'_>) };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (guard.current)()))
            .unwrap_or(false)
    }
    extern "C" fn window_admit(
        context: *mut c_void,
        bundle: *const c_char,
        version: *const c_char,
        os: *const c_char,
    ) -> bool {
        if !window_current(context) || bundle.is_null() || version.is_null() || os.is_null() {
            return false;
        }
        // SAFETY: as in `window_current`, which has just checked `context` is non-null.
        let guard = unsafe { &*(context as *const WindowGuard<'_>) };
        // SAFETY: all three are non-null (checked above) and point at NUL-terminated UTF-8
        // that the native caller owns and keeps alive until this callback returns.
        let strings = unsafe {
            [
                std::ffi::CStr::from_ptr(bundle),
                std::ffi::CStr::from_ptr(version),
                std::ffi::CStr::from_ptr(os),
            ]
        };
        let [Ok(bundle), Ok(version), Ok(os)] = strings.map(|s| s.to_str()) else {
            return false;
        };
        guard.policy.admits(bundle, version, os)
    }
    pub(super) fn capture_window(
        policy: &crate::window_context::WindowSourcePolicy,
        current: &dyn Fn() -> bool,
    ) -> crate::window_context::WindowResult<crate::window_context::NativeWindow> {
        use crate::window_context::WindowError as E;
        let mut guard = WindowGuard { policy, current };
        let mut output = WindowInfo {
            text: std::ptr::null_mut(),
            reason: 0,
            source_app: [0; 128],
            source_digest: [0; 65],
            document_label: [0; 1025],
            start: 0,
            length: 0,
            truncated: false,
            has_bounds: false,
            bounds: [0.0; 4],
        };
        // SAFETY: both callbacks match `WindowGuard`/`WindowAdmission`; `guard` and `output`
        // are live, exclusive stack values that outlive this synchronous call, and the native
        // side never retains `context` after returning.
        unsafe {
            jargon_context_window_capture(
                window_current,
                window_admit,
                (&mut guard as *mut WindowGuard<'_>).cast(),
                &mut output,
            )
        };
        if output.text.is_null() {
            return Err(match output.reason {
                1 => E::PermissionRequired,
                2 => E::SourceDenied,
                3 => E::SensitiveSource,
                4 => E::SourceChanged,
                5 => E::EmptyWindow,
                6 => E::UnsupportedWindow,
                7 => E::Deadline,
                8 => E::Cancelled,
                _ => E::Unavailable,
            });
        }
        // SAFETY: a non-null `text` is a NUL-terminated `strdup` copy owned by this side until
        // it is released below.
        let bytes = unsafe { std::ffi::CStr::from_ptr(output.text) }.to_bytes();
        // The native side returns a linearized tree; grouping it into messages and choosing the
        // reply target happens here, where it is covered by fixtures.
        let result = std::str::from_utf8(bytes)
            .map_err(|_| E::InvalidInput)
            .and_then(|raw| crate::thread_extract::AxDump::parse(raw).ok_or(E::InvalidInput))
            .and_then(|dump| {
                crate::thread_extract::extract_within(&dump, policy.render_bytes())
                    .map(|rendered| (rendered, dump.clipped))
                    .ok_or(E::EmptyWindow)
            })
            .and_then(|(rendered, clipped)| {
                if rendered.text.len() > crate::window_context::MAX_WINDOW_BYTES {
                    return Err(E::InvalidInput);
                }
                Ok(crate::window_context::NativeWindow {
                    visible_utf16_start: 0,
                    visible_utf16_length: rendered.text.encode_utf16().count() as u32,
                    truncated: output.truncated || clipped || rendered.truncated,
                    text: rendered.text,
                    thread: rendered.facts,
                    destination: rendered.destination,
                    source_digest: decode(&output.source_digest),
                    source_app: decode(&output.source_app),
                    document_label: decode(&output.document_label),
                    bounds: output
                        .has_bounds
                        .then_some(crate::window_context::WindowBounds {
                            x: output.bounds[0],
                            y: output.bounds[1],
                            width: output.bounds[2],
                            height: output.bounds[3],
                        }),
                })
            });
        // SAFETY: `text` came from the native `strdup` and is released exactly once, after the
        // last read of `bytes`; the release zeroes it before `free`.
        unsafe { jargon_window_release_string(output.text) };
        result
    }
}
