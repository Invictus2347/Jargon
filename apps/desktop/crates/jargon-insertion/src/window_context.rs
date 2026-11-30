//! Explicit focused-visible-window evidence. Separate consent/policy from selection.
use crate::context_source::{self, ContextKind, Failure, NativeSource};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::time::Duration;
use ts_rs::TS;

pub use crate::context_source::{
    ContextMode as WindowMode, ContextRoute as WindowRoute, RouteBinding as WindowRouteBinding,
};

#[derive(Clone, serde::Serialize, schemars::JsonSchema, ts_rs::TS)]
pub struct SourceProofV1 {
    pub schema_version: u32,
    pub source_id: String,
    pub snapshot_id: String,
    pub text_sha256: String,
    pub adapter: String,
}

pub const MAX_WINDOW_BYTES: usize = 12 * 1024;
pub const WINDOW_DEADLINE: Duration = Duration::from_millis(900);
pub const WINDOW_FRESHNESS: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum WindowError {
    Disabled,
    ConsentRequired,
    PermissionRequired,
    SourceDenied,
    SensitiveSource,
    SourceChanged,
    EmptyWindow,
    UnsupportedWindow,
    Deadline,
    Cancelled,
    Expired,
    PolicyChanged,
    RouteChanged,
    InvalidInput,
    Unavailable,
}
impl WindowError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled => {
                "Window context is off for this mode. Use an explicit Jargonize action."
            }
            Self::ConsentRequired => {
                "Approve focused-visible-text processing for this connection before including it."
            }
            Self::PermissionRequired => {
                "Accessibility is needed to read focused visible text. You can enter context manually."
            }
            Self::SourceDenied | Self::SensitiveSource => {
                "Jargon doesn't read password fields, password managers or the lock screen."
            }
            Self::SourceChanged => {
                "The source changed during collection. Select the intended text and try again."
            }
            Self::EmptyWindow => "The focused window has no readable text. Try the screenshot or OCR source.",
            Self::UnsupportedWindow => {
                "This app didn't share its window text. Try the screenshot or OCR source."
            }
            Self::Deadline => {
                "The source did not respond in time. Refresh or explicitly omit window context."
            }
            Self::Cancelled => "Window collection was cancelled.",
            Self::Expired => "Window context expired. Refresh it or omit it in a new revision.",
            Self::PolicyChanged | Self::RouteChanged => {
                "The context policy or connection changed. Review a new window request."
            }
            Self::InvalidInput | Self::Unavailable => {
                "Window context is unavailable. Your Original remains available."
            }
        }
    }
}
pub type WindowResult<T> = Result<T, WindowError>;
impl From<Failure> for WindowError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Disabled => Self::Disabled,
            Failure::ConsentRequired => Self::ConsentRequired,
            Failure::SourceDenied => Self::SourceDenied,
            Failure::SourceChanged => Self::SourceChanged,
            Failure::Empty => Self::EmptyWindow,
            Failure::Deadline => Self::Deadline,
            Failure::Cancelled => Self::Cancelled,
            Failure::Expired => Self::Expired,
            Failure::PolicyChanged => Self::PolicyChanged,
            Failure::RouteChanged => Self::RouteChanged,
            Failure::InvalidInput => Self::InvalidInput,
            Failure::Unavailable => Self::Unavailable,
        }
    }
}

/// Focused window text: the readable text of the foreground window, read as a transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowKind;
pub type WindowConsent = context_source::Consent<WindowKind>;
pub type WindowSourceAdmission = context_source::SourceAdmission<WindowKind>;
pub type WindowSourcePolicy = context_source::SourcePolicy<WindowKind>;
pub type WindowBroker = context_source::Broker<WindowKind>;
pub type CapturedWindow = context_source::Captured<WindowKind>;
pub type FrozenWindow = context_source::Frozen<WindowKind>;
pub type WindowEvidence = context_source::Evidence<WindowKind>;

impl WindowConsent {
    /// Only the native consent service may call this after a WindowText grant.
    pub fn window_text_grant(binding: WindowRouteBinding) -> WindowResult<Self> {
        Self::grant(binding)
    }
}
impl WindowSourcePolicy {
    /// Sizes the window transcript for the connected model's context window.
    pub fn with_render_bytes(mut self, bytes: usize) -> Self {
        self.render_bytes = bytes.clamp(
            crate::thread_extract::MIN_RENDER_BYTES,
            crate::thread_extract::MAX_RENDER_CEILING,
        );
        self
    }
    pub fn render_bytes(&self) -> usize {
        self.render_bytes
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WindowSourceAdapter {
    TextEditFocusedVisibleText,
    #[cfg(feature = "native-fixture")]
    SyntheticNativeField,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct WindowContextPreview {
    pub context_id: String,
    pub source_app: String,
    // Local display label only; never exported to the model as source_identity.
    pub document_label: String,
    pub source_proof: SourceProofV1,
    pub omissions: Vec<String>,
    pub captured_unix_ms: f64,
    pub age_ms: u32,
    pub visible_utf16_start: u32,
    pub visible_utf16_length: u32,
    pub bounds: Option<WindowBounds>,
    pub truncated: bool,
    pub text: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeWindow {
    pub(crate) source_digest: String,
    pub(crate) text: String,
    pub(crate) source_app: String,
    pub(crate) document_label: String,
    pub(crate) visible_utf16_start: u32,
    pub(crate) visible_utf16_length: u32,
    pub(crate) bounds: Option<WindowBounds>,
    pub(crate) truncated: bool,
    /// Reply facts when the window was recognized as a mail thread. Native only.
    #[serde(skip)]
    pub(crate) thread: Option<crate::thread_extract::ThreadFacts>,
    /// The focused field that will receive the result and the text around its cursor.
    #[serde(skip)]
    pub(crate) destination: Option<crate::destination::DestinationFacts>,
}
impl Drop for NativeWindow {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.text.zeroize();
        self.document_label.zeroize();
    }
}
impl NativeSource for NativeWindow {
    fn text(&self) -> &str {
        &self.text
    }
    fn source_app(&self) -> &str {
        &self.source_app
    }
    fn document_label(&self) -> &str {
        &self.document_label
    }
    fn span(&self) -> (u32, u32) {
        (self.visible_utf16_start, self.visible_utf16_length)
    }
    fn bounds(&self) -> Option<[f64; 4]> {
        self.bounds.as_ref().map(|b| [b.x, b.y, b.width, b.height])
    }
    fn truncated(&self) -> bool {
        self.truncated
    }
    fn source_digest(&self) -> Option<&str> {
        Some(&self.source_digest)
    }
}
/// Native-only facts read with the window text.
pub struct WindowFacts {
    /// Structured reply facts for the same text, when the window was a recognizable thread.
    pub thread: Option<crate::thread_extract::ThreadFacts>,
    /// The focused field and the text around its cursor, for the same capture.
    pub destination: Option<crate::destination::DestinationFacts>,
}
impl ContextKind for WindowKind {
    type Error = WindowError;
    type Adapter = WindowSourceAdapter;
    type Native = NativeWindow;
    type Preview = WindowContextPreview;
    type Facts = WindowFacts;
    const MAX_BYTES: usize = MAX_WINDOW_BYTES;
    const DEADLINE: Duration = WINDOW_DEADLINE;
    const FRESHNESS: Duration = WINDOW_FRESHNESS;
    const IDENTITY: &'static str = "window";
    const SPAN: &'static str = "visible_utf16";
    fn bundle(adapter: WindowSourceAdapter) -> &'static str {
        match adapter {
            WindowSourceAdapter::TextEditFocusedVisibleText => "com.apple.TextEdit",
            #[cfg(feature = "native-fixture")]
            WindowSourceAdapter::SyntheticNativeField => "com.jargon.insertion-fixture",
        }
    }
    fn read(
        policy: &WindowSourcePolicy,
        current: &dyn Fn() -> bool,
        proof: context_source::BrokerRead,
    ) -> WindowResult<NativeWindow> {
        crate::window_native::capture_window(policy, current, proof)
    }
    fn preview(
        id: &str,
        source: &NativeWindow,
        captured_unix_ms: f64,
        age_ms: u32,
    ) -> WindowContextPreview {
        WindowContextPreview {
            context_id: id.into(),
            source_app: source.source_app.clone(),
            document_label: source.document_label.clone(),
            source_proof: SourceProofV1 {
                schema_version: 1,
                source_id: source.source_digest.clone(),
                snapshot_id: id.into(),
                text_sha256: format!("{:x}", sha2::Sha256::digest(source.text.as_bytes())),
                adapter: "textedit_focused_visible_v1".into(),
            },
            omissions: vec!["Text is grouped by message when the window is a mail thread, keeping the latest messages. Quoted history, buttons, menus, images, the reply box and password fields were omitted; this is not a complete window snapshot.".into()],
            captured_unix_ms,
            age_ms,
            visible_utf16_start: source.visible_utf16_start,
            visible_utf16_length: source.visible_utf16_length,
            bounds: source.bounds.clone(),
            truncated: source.truncated,
            text: source.text.clone(),
        }
    }
    fn facts(source: &NativeWindow) -> WindowFacts {
        WindowFacts {
            thread: source.thread.clone(),
            destination: source.destination.clone(),
        }
    }
}

#[cfg(all(test, target_os = "macos", feature = "native-fixture"))]
mod tests {
    use super::*;
    #[test]
    fn actual_cocoa_visible_bounding_preserves_interior_clusters_and_rejects_oversize() {
        use std::ffi::{c_char, CStr, CString};
        extern "C" {
            fn jargon_window_bounded_fixture(text: *const c_char) -> *mut c_char;
            fn jargon_window_release_string(text: *mut c_char);
        }
        let run = |text: &str| {
            let input = CString::new(text).unwrap();
            let raw = unsafe { jargon_window_bounded_fixture(input.as_ptr()) };
            if raw.is_null() {
                return None;
            }
            let output = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
            unsafe { jargon_window_release_string(raw) };
            Some(output)
        };
        let inside = "  e\u{301} 👩🏽‍💻\r\nlast  ";
        assert_eq!(run(&format!("X{inside}Y")), Some(inside.into()));
        assert_eq!(run("👩🏽‍💻middle👩🏽‍💻"), Some("middle".into()));
        assert_eq!(run("xy"), None);
        assert_eq!(run(""), None);
        assert_eq!(run(&"a".repeat(4097)), None);
        let output = run(&"界".repeat(4096)).unwrap();
        assert!(output.len() <= MAX_WINDOW_BYTES);
        assert_eq!(output.chars().count(), 4094);
    }
}
