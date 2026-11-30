use crate::{
    AdapterId, AppFocus, Backend, ClipboardAfter, ClipboardRecovery, FocusIntent, FocusProbe,
    InsertIntent, NativeResult, Outcome, PasteReport, Qualification, Reason, Receipt, Recovery,
    SelectionPreview, Strategy, Target, TargetMetadata,
};
pub(crate) struct NativeBackend;
pub(crate) fn capture_semantic_selection(
    policy: &crate::selection_context::SourcePolicy,
    current: &dyn Fn() -> bool,
    _: crate::context_source::BrokerRead,
) -> crate::selection_context::SelectionResult<crate::selection_context::NativeSelection> {
    #[cfg(target_os = "macos")]
    {
        mac::capture_selection(policy, current)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (policy, current);
        Err(crate::selection_context::SelectionError::Unavailable)
    }
}
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::ffi::{c_char, c_void};
    use zeroize::Zeroizing;
    #[repr(C)]
    struct CaptureInfo {
        target: *mut c_void,
        reason: i32,
        adapter: i32,
        selected: bool,
        direct: bool,
        version: [u8; 128],
        os_build: [u8; 64],
    }
    impl Default for CaptureInfo {
        fn default() -> Self {
            Self {
                target: std::ptr::null_mut(),
                reason: 0,
                adapter: 0,
                selected: false,
                direct: false,
                version: [0; 128],
                os_build: [0; 64],
            }
        }
    }
    #[repr(C)]
    struct ResultInfo {
        outcome: i32,
        reason: i32,
        restored: i32,
        recovery: *mut c_void,
        clipboard_recovery: *mut c_void,
    }
    type Guard = extern "C" fn(*mut c_void) -> bool;
    #[repr(C)]
    struct SelectionInfo {
        text: *mut c_char,
        reason: i32,
        source_app: [u8; 128],
        document_label: [u8; 1025],
        start: u32,
        length: u32,
        truncated: bool,
        has_bounds: bool,
        bounds: [f64; 4],
    }
    extern "C" {
        fn jargon_context_selection_capture(
            guard: Guard,
            admit: extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char) -> bool,
            context: *mut c_void,
            output: *mut SelectionInfo,
        );
        fn jargon_insertion_permission(request: bool) -> bool;
        fn jargon_insertion_capture(
            admit: extern "C" fn(*mut c_void, i32, *const c_char, *const c_char) -> bool,
            context: *mut c_void,
            output: *mut CaptureInfo,
        );
        fn jargon_insertion_selection_preview(
            target: *mut c_void,
            length: *mut u64,
            truncated: *mut bool,
        ) -> *mut c_char;
        fn jargon_insertion_release_string(text: *mut c_char);
        fn jargon_insertion_release_target(target: *mut c_void);
        fn jargon_insertion_restore_clipboard(
            recovery: *mut c_void,
            guard: Guard,
            context: *mut c_void,
        ) -> i32;
        fn jargon_insertion_release_recovery(recovery: *mut c_void);
        fn jargon_insertion_dispatch(
            target: *mut c_void,
            text: *const c_char,
            replace: bool,
            return_focus: bool,
            clipboard: bool,
            guard: Guard,
            context: *mut c_void,
        ) -> ResultInfo;
        fn jargon_insertion_restore(
            recovery: *mut c_void,
            text: *const c_char,
            guard: Guard,
            context: *mut c_void,
        ) -> ResultInfo;
        fn jargon_insertion_copy(text: *const c_char) -> i32;
        fn jargon_auto_front(output: *mut AutoFront) -> bool;
        fn jargon_auto_probe(pid: i32, seconds: u64, micros: u64, output: *mut AutoProbe);
        #[cfg(test)]
        fn jargon_insertion_command_v_keycode_for(source_id: *const c_char) -> i32;
        fn jargon_auto_held_modifiers() -> u32;
        fn jargon_auto_paste(
            text: *const c_char,
            pid: i32,
            seconds: u64,
            micros: u64,
            settle: extern "C" fn(bool, i32, bool) -> i32,
            output: *mut AutoPaste,
        ) -> i32;
    }
    #[repr(C)]
    #[derive(Default)]
    struct AutoPaste {
        receipt: i32,
        clipboard: i32,
    }
    /// The native settle step asks this, on the main thread, what to do with the clipboard.
    extern "C" fn settle(posted: bool, receipt: i32, owned: bool) -> i32 {
        crate::auto::settle(posted, Receipt::from_native(receipt), owned) as i32
    }
    #[repr(C)]
    #[derive(Default)]
    struct AutoFront {
        pid: i32,
        birth_seconds: u64,
        birth_micros: u64,
        executable: bool,
    }
    #[repr(C)]
    #[derive(Default)]
    struct AutoProbe {
        trusted: bool,
        front_matches: bool,
        secure_input: bool,
        secure_field: bool,
        field: i32,
    }
    struct SelectionGuard<'a> {
        policy: &'a crate::selection_context::SourcePolicy,
        current: &'a dyn Fn() -> bool,
    }
    extern "C" fn selection_current(context: *mut c_void) -> bool {
        if context.is_null() {
            return false;
        }
        // SAFETY: `context` is the `SelectionGuard` that `capture_selection` passes to
        // `jargon_context_selection_capture`; it lives on that caller's stack, which stays
        // blocked in the call for as long as the native side may invoke this callback.
        let guard = unsafe { &*(context as *const SelectionGuard<'_>) };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (guard.current)()))
            .unwrap_or(false)
    }
    extern "C" fn selection_admit(
        context: *mut c_void,
        bundle: *const c_char,
        version: *const c_char,
        os: *const c_char,
    ) -> bool {
        if !selection_current(context) || bundle.is_null() || version.is_null() || os.is_null() {
            return false;
        }
        // SAFETY: as in `selection_current`, which has just checked `context` is non-null.
        let guard = unsafe { &*(context as *const SelectionGuard<'_>) };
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
    pub(super) fn capture_selection(
        policy: &crate::selection_context::SourcePolicy,
        current: &dyn Fn() -> bool,
    ) -> crate::selection_context::SelectionResult<crate::selection_context::NativeSelection> {
        use crate::selection_context::SelectionError as E;
        let mut guard = SelectionGuard { policy, current };
        let mut output = SelectionInfo {
            text: std::ptr::null_mut(),
            reason: 0,
            source_app: [0; 128],
            document_label: [0; 1025],
            start: 0,
            length: 0,
            truncated: false,
            has_bounds: false,
            bounds: [0.0; 4],
        };
        // SAFETY: both callbacks match `JargonGuard`/`JargonSourceAdmission`; `guard` and
        // `output` are live, exclusive stack values that outlive this synchronous call, and the
        // native side never retains `context` after returning.
        unsafe {
            jargon_context_selection_capture(
                selection_current,
                selection_admit,
                (&mut guard as *mut SelectionGuard<'_>).cast(),
                &mut output,
            )
        };
        if output.text.is_null() {
            return Err(match output.reason {
                1 => E::PermissionRequired,
                2 => E::SourceDenied,
                3 => E::SensitiveSource,
                4 => E::SourceChanged,
                5 => E::EmptySelection,
                6 => E::UnsupportedSelection,
                7 => E::Deadline,
                8 => E::Cancelled,
                _ => E::Unavailable,
            });
        }
        // SAFETY: a non-null `text` is a NUL-terminated `strdup` copy owned by this side until
        // it is released below.
        let bytes = unsafe { std::ffi::CStr::from_ptr(output.text) }.to_bytes();
        let result = if bytes.len() > crate::selection_context::MAX_SELECTION_BYTES {
            Err(E::InvalidInput)
        } else {
            std::str::from_utf8(bytes)
                .map_err(|_| E::InvalidInput)
                .map(|text| crate::selection_context::NativeSelection {
                    text: text.into(),
                    source_app: decode(&output.source_app),
                    document_label: decode(&output.document_label),
                    selected_utf16_start: output.start,
                    selected_utf16_length: output.length,
                    truncated: output.truncated,
                    bounds: output.has_bounds.then_some(
                        crate::selection_context::SelectionBounds {
                            x: output.bounds[0],
                            y: output.bounds[1],
                            width: output.bounds[2],
                            height: output.bounds[3],
                        },
                    ),
                })
        };
        // SAFETY: `text` came from the native `strdup` and is released exactly once, after the
        // last read of `bytes`; the release zeroes it before `free`.
        unsafe { jargon_insertion_release_string(output.text) };
        result
    }
    struct NativeTarget {
        raw: *mut c_void,
        metadata: TargetMetadata,
    }
    // SAFETY: the retained native object is immutable between serialized broker calls;
    // AX messaging is thread-safe and all AppKit writes marshal to its main queue.
    unsafe impl Send for NativeTarget {}
    struct NativeClipboard(*mut c_void);
    // SAFETY: the clipboard lease is only touched through `jargon_insertion_restore_clipboard`,
    // which does its pasteboard work on the main queue, and it is never shared, only moved.
    unsafe impl Send for NativeClipboard {}
    impl Drop for NativeClipboard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the +1 retain handed over in `ResultInfo.clipboard_recovery`,
            // owned only by this value and released once here.
            unsafe { jargon_insertion_release_recovery(self.0) }
        }
    }
    impl ClipboardRecovery for NativeClipboard {
        fn restore(&mut self, authorize: &mut dyn FnMut() -> bool) -> Result<(), Reason> {
            let mut guard = GuardContext {
                callback: authorize,
            };
            // SAFETY: `self.0` is a live lease (released only on drop); `guard` outlives the
            // call, which runs `check` synchronously while this thread waits and keeps no
            // reference to it afterwards.
            let code = unsafe {
                jargon_insertion_restore_clipboard(
                    self.0,
                    check,
                    (&mut guard as *mut GuardContext<'_>).cast(),
                )
            };
            if code == 0 {
                Ok(())
            } else {
                Err(Reason::from_native(code))
            }
        }
    }
    struct NativeRecovery(*mut c_void);
    // SAFETY: as for `NativeTarget`: the recovery record is only read and updated inside
    // serialized native calls, and is moved, never shared.
    unsafe impl Send for NativeRecovery {}
    impl Drop for NativeTarget {
        fn drop(&mut self) {
            // SAFETY: `raw` is the +1 retain from `jargon_insertion_capture`, owned only by
            // this value and released once here.
            unsafe { jargon_insertion_release_target(self.raw) }
        }
    }
    impl Drop for NativeRecovery {
        fn drop(&mut self) {
            // SAFETY: `self.0` is the +1 retain handed over in `ResultInfo.recovery`, owned
            // only by this value and released once here.
            unsafe { jargon_insertion_release_recovery(self.0) }
        }
    }
    struct GuardContext<'a> {
        callback: &'a mut dyn FnMut() -> bool,
    }
    extern "C" fn check(context: *mut c_void) -> bool {
        if context.is_null() {
            return false;
        }
        // SAFETY: `context` is the caller's stack `GuardContext`. C invokes this at most once
        // per call, either on the calling thread or on the main queue while the calling thread
        // is blocked in that same call, so the exclusive borrow cannot alias, and C never
        // retains the pointer.
        let guard = unsafe { &mut *(context as *mut GuardContext<'_>) };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (guard.callback)()))
            .unwrap_or(false)
    }
    fn text_buffer(text: &str) -> Zeroizing<Vec<u8>> {
        let mut bytes = Zeroizing::new(text.as_bytes().to_vec());
        bytes.push(0);
        bytes
    }
    fn decode(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
    }
    fn convert(result: ResultInfo) -> NativeResult {
        let outcome = match result.outcome {
            2 => Outcome::VerifiedInserted,
            1 => Outcome::AttemptedUnverified,
            _ => Outcome::NotInserted,
        };
        NativeResult {
            outcome,
            reason: Reason::from_native(result.reason),
            restored: match result.restored {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
            clipboard_recovery: if result.clipboard_recovery.is_null() {
                None
            } else {
                Some(Box::new(NativeClipboard(result.clipboard_recovery)))
            },
            recovery: if result.recovery.is_null() {
                None
            } else {
                Some(Box::new(NativeRecovery(result.recovery)))
            },
        }
    }
    struct AdmissionContext<'a> {
        qualifications: &'a [Qualification],
    }

    extern "C" fn admit_target(
        context: *mut c_void,
        adapter: i32,
        version: *const c_char,
        os_build: *const c_char,
    ) -> bool {
        if context.is_null() || version.is_null() || os_build.is_null() {
            return false;
        }
        let adapter = match adapter {
            1 => AdapterId::TextEditPlainText,
            2 => AdapterId::SyntheticNativeField,
            _ => return false,
        };
        // SAFETY: `context` is the `AdmissionContext` that `capture` passes to
        // `jargon_insertion_capture`, alive on that caller's stack for the whole call.
        let context = unsafe { &*(context as *const AdmissionContext<'_>) };
        // SAFETY: both are non-null (checked above) NUL-terminated strings owned by the native
        // caller for the duration of this callback.
        let (version, os_build) = unsafe {
            (
                std::ffi::CStr::from_ptr(version),
                std::ffi::CStr::from_ptr(os_build),
            )
        };
        let (Ok(version), Ok(os_build)) = (version.to_str(), os_build.to_str()) else {
            return false;
        };
        context.qualifications.iter().any(|record| {
            record.adapter == adapter
                && record.app_version == version
                && record.macos_build == os_build
                && !record.evidence_id.trim().is_empty()
        })
    }

    impl Backend for NativeBackend {
        fn capture(&self, qualifications: &[Qualification]) -> Result<Box<dyn Target>, Reason> {
            let mut info = CaptureInfo::default();
            let mut context = AdmissionContext { qualifications };
            // SAFETY: `admit_target` matches `JargonTargetAdmission`; `context` and `info` are
            // exclusive stack values that outlive this synchronous call.
            unsafe {
                jargon_insertion_capture(
                    admit_target,
                    (&mut context as *mut AdmissionContext<'_>).cast(),
                    &mut info,
                )
            };
            if info.reason != 0 || info.target.is_null() {
                if !info.target.is_null() {
                    // SAFETY: a non-null target is a +1 retain that nothing else owns yet.
                    unsafe { jargon_insertion_release_target(info.target) }
                }
                return Err(if info.reason == 0 {
                    Reason::TargetUnavailable
                } else {
                    Reason::from_native(info.reason)
                });
            }
            Ok(Box::new(NativeTarget {
                raw: info.target,
                metadata: TargetMetadata {
                    adapter: match info.adapter {
                        1 => AdapterId::TextEditPlainText,
                        2 => AdapterId::SyntheticNativeField,
                        _ => AdapterId::Unsupported,
                    },
                    version: decode(&info.version),
                    os_build: decode(&info.os_build),
                    selected: info.selected,
                    direct: info.direct,
                },
            }))
        }
        fn permission(&self, request: bool) -> bool {
            // SAFETY: no pointers cross; the call only reads (and optionally prompts for) the
            // process's Accessibility trust.
            unsafe { jargon_insertion_permission(request) }
        }
        fn copy(&self, text: &str) -> Result<(), Reason> {
            let bytes = text_buffer(text);
            // SAFETY: `bytes` is NUL-terminated and outlives the call; the native side copies it
            // into an NSString before returning.
            let code = unsafe { jargon_insertion_copy(bytes.as_ptr().cast()) };
            if code == 0 {
                Ok(())
            } else {
                Err(Reason::from_native(code))
            }
        }
        fn front_app(&self) -> Option<AppFocus> {
            let mut out = AutoFront::default();
            // SAFETY: `out` is a `repr(C)` match for the native `AutoFront`, written in place.
            unsafe { jargon_auto_front(&mut out) }.then_some(AppFocus {
                pid: out.pid,
                birth_seconds: out.birth_seconds,
                birth_micros: out.birth_micros,
                executable: out.executable,
            })
        }
        fn probe(&self, focus: &AppFocus) -> FocusProbe {
            let mut out = AutoProbe::default();
            // SAFETY: `out` is a `repr(C)` match for the native `AutoProbe`, written in place.
            unsafe {
                jargon_auto_probe(focus.pid, focus.birth_seconds, focus.birth_micros, &mut out)
            };
            FocusProbe {
                trusted: out.trusted,
                front_matches: out.front_matches,
                secure_input: out.secure_input,
                secure_field: out.secure_field,
                field: crate::FieldProbe::from_native(out.field),
            }
        }
        fn paste(&self, text: &str, focus: &AppFocus) -> Result<PasteReport, Reason> {
            // Before the clipboard is touched: give the user a moment to let go of the
            // shortcut's modifiers. Whatever is still held is released by the chord itself.
            crate::auto::wait_for_modifier_release(
                // SAFETY: takes no arguments and only reads the HID modifier state.
                || unsafe { jargon_auto_held_modifiers() } as u8,
                std::thread::sleep,
            );
            let bytes = text_buffer(text);
            let mut out = AutoPaste::default();
            // SAFETY: `bytes` is NUL-terminated and outlives the call, which copies it; `settle`
            // matches `JargonSettle` and holds no state; `out` is a `repr(C)` match for the
            // native `AutoPaste`, written in place.
            let code = unsafe {
                jargon_auto_paste(
                    bytes.as_ptr().cast(),
                    focus.pid,
                    focus.birth_seconds,
                    focus.birth_micros,
                    settle,
                    &mut out,
                )
            };
            if code == 0 {
                Ok(PasteReport {
                    receipt: Receipt::from_native(out.receipt),
                    clipboard: match out.clipboard {
                        1 => ClipboardAfter::Restored,
                        0 => ClipboardAfter::Transcript,
                        _ => ClipboardAfter::NewerCopy,
                    },
                })
            } else {
                Err(Reason::from_native(code))
            }
        }
    }
    impl Target for NativeTarget {
        fn metadata(&self) -> TargetMetadata {
            self.metadata.clone()
        }
        fn selection_preview(&self) -> Result<SelectionPreview, Reason> {
            let mut length = 0;
            let mut truncated = false;
            // SAFETY: `self.raw` is the live retained target; both out-pointers are exclusive
            // stack values written before the call returns.
            let raw = unsafe {
                jargon_insertion_selection_preview(self.raw, &mut length, &mut truncated)
            };
            if raw.is_null() {
                return Err(Reason::ProofIncomplete);
            }
            // SAFETY: a non-null result is a NUL-terminated `strdup` copy owned by this side.
            let text = unsafe { std::ffi::CStr::from_ptr(raw) }
                .to_string_lossy()
                .into_owned();
            // SAFETY: released exactly once, after its last read above.
            unsafe { jargon_insertion_release_string(raw) };
            Ok(SelectionPreview {
                text,
                truncated,
                selected_utf16_length: length,
            })
        }
        fn dispatch(
            &mut self,
            text: &str,
            intent: InsertIntent,
            focus: FocusIntent,
            strategy: Strategy,
            authorize: &mut dyn FnMut() -> bool,
        ) -> NativeResult {
            let bytes = text_buffer(text);
            let mut guard = GuardContext {
                callback: authorize,
            };
            // SAFETY: `self.raw` is the live retained target; `bytes` is NUL-terminated and
            // outlives the call; `guard` outlives the call and `check` is invoked at most once,
            // synchronously, as described there.
            convert(unsafe {
                jargon_insertion_dispatch(
                    self.raw,
                    bytes.as_ptr().cast(),
                    intent == InsertIntent::ReplaceSelectionExplicitly,
                    focus == FocusIntent::ReturnToRecordedTargetExplicitly,
                    strategy == Strategy::ClipboardPaste,
                    check,
                    (&mut guard as *mut GuardContext<'_>).cast(),
                )
            })
        }
    }
    impl Recovery for NativeRecovery {
        fn restore(&mut self, original: &str, authorize: &mut dyn FnMut() -> bool) -> NativeResult {
            let bytes = text_buffer(original);
            let mut guard = GuardContext {
                callback: authorize,
            };
            // SAFETY: `self.0` is the live retained recovery record; `bytes` and `guard`
            // outlive the call, and `check` is invoked at most once, synchronously.
            convert(unsafe {
                jargon_insertion_restore(
                    self.0,
                    bytes.as_ptr().cast(),
                    check,
                    (&mut guard as *mut GuardContext<'_>).cast(),
                )
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn native_preflight_requires_exact_reviewed_version_and_os() {
            let mut record = Qualification {
                adapter: AdapterId::TextEditPlainText,
                strategy: Strategy::DirectAccessibility,
                app_version: "fixture-version".into(),
                macos_build: "fixture-os".into(),
                evidence_id: "synthetic-test-only".into(),
            };
            let mut context = AdmissionContext {
                qualifications: std::slice::from_ref(&record),
            };
            let pointer = (&mut context as *mut AdmissionContext<'_>).cast();
            let version = c"fixture-version".as_ptr();
            let os_build = c"fixture-os".as_ptr();
            assert!(admit_target(pointer, 1, version, os_build));
            assert!(!admit_target(
                pointer,
                1,
                c"other-version".as_ptr(),
                os_build
            ));
            assert!(!admit_target(pointer, 1, version, c"other-os".as_ptr()));
            assert!(!admit_target(pointer, 2, version, os_build));
            assert!(!admit_target(pointer, 0, version, os_build));
            record.evidence_id.clear();
            assert!(!admit_target(pointer, 1, version, os_build));
        }

        fn command_v(layout: &std::ffi::CStr) -> i32 {
            // SAFETY: the pointer is a valid NUL-terminated string for the call.
            unsafe { jargon_insertion_command_v_keycode_for(layout.as_ptr()) }
        }

        // Pasting with the US "V" key types "." on Dvorak instead of pasting, so
        // the keycode must follow the layout the user actually types with.
        #[test]
        fn command_v_follows_the_installed_keyboard_layout() {
            const ANSI_V: i32 = 9;
            const ANSI_PERIOD: i32 = 47;
            assert_eq!(command_v(c"com.apple.keylayout.US"), ANSI_V);
            assert_eq!(command_v(c"com.apple.keylayout.French"), ANSI_V);
            assert_eq!(command_v(c"com.apple.keylayout.Dvorak"), ANSI_PERIOD);
            // Command switches this layout back to QWERTY positions.
            assert_eq!(command_v(c"com.apple.keylayout.DVORAK-QWERTYCMD"), ANSI_V);
            assert_eq!(command_v(c"com.apple.keylayout.not-installed"), -1);
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Backend for NativeBackend {
    fn capture(&self, _qualifications: &[Qualification]) -> Result<Box<dyn Target>, Reason> {
        Err(Reason::NativeUnavailable)
    }
    fn permission(&self, _request: bool) -> bool {
        false
    }
    fn copy(&self, _text: &str) -> Result<(), Reason> {
        Err(Reason::NativeUnavailable)
    }
}
