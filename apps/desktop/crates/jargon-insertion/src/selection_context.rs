//! Explicit, read-only semantic selection. Never shares insertion proof or preview authority.
use crate::context_source::{self, ContextKind, Failure, NativeSource};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use ts_rs::TS;

pub use crate::context_source::{ContextMode as SelectionMode, ContextRoute, RouteBinding};

pub const MAX_SELECTION_BYTES: usize = 12 * 1024;
pub const SELECTION_DEADLINE: Duration = Duration::from_millis(750);
pub const SELECTION_FRESHNESS: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum SelectionError {
    Disabled,
    ConsentRequired,
    PermissionRequired,
    SourceDenied,
    SensitiveSource,
    SourceChanged,
    EmptySelection,
    UnsupportedSelection,
    Deadline,
    Cancelled,
    Expired,
    PolicyChanged,
    RouteChanged,
    InvalidInput,
    Unavailable,
}
impl SelectionError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled => {
                "Selection context is off for this mode. Use an explicit Jargonize action."
            }
            Self::ConsentRequired => {
                "Approve selected-text processing for this connection before including it."
            }
            Self::PermissionRequired => {
                "Accessibility is needed to read selected text. You can enter context manually."
            }
            Self::SourceDenied | Self::SensitiveSource => {
                "Jargon doesn't read password fields, password managers or the lock screen."
            }
            Self::SourceChanged => {
                "The source changed during collection. Select the intended text and try again."
            }
            Self::EmptySelection => "Select text in the source application first.",
            Self::UnsupportedSelection => {
                "This app didn't share its selected text. Paste the text into your draft instead."
            }
            Self::Deadline => {
                "The source did not respond in time. Refresh or explicitly omit selection context."
            }
            Self::Cancelled => "Selection collection was cancelled.",
            Self::Expired => "Selection context expired. Refresh it or omit it in a new revision.",
            Self::PolicyChanged | Self::RouteChanged => {
                "The context policy or connection changed. Review a new selection request."
            }
            Self::InvalidInput | Self::Unavailable => {
                "Selection context is unavailable. Your Original remains available."
            }
        }
    }
}
pub type SelectionResult<T> = Result<T, SelectionError>;
impl From<Failure> for SelectionError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Disabled => Self::Disabled,
            Failure::ConsentRequired => Self::ConsentRequired,
            Failure::SourceDenied => Self::SourceDenied,
            Failure::SourceChanged => Self::SourceChanged,
            Failure::Empty => Self::EmptySelection,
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

/// Selected text: whatever the user has selected in the foreground app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SelectionKind;
pub type RouteConsent = context_source::Consent<SelectionKind>;
pub type SourceAdmission = context_source::SourceAdmission<SelectionKind>;
pub type SourcePolicy = context_source::SourcePolicy<SelectionKind>;
pub type SelectionBroker = context_source::Broker<SelectionKind>;
pub type CapturedSelection = context_source::Captured<SelectionKind>;
pub type FrozenSelection = context_source::Frozen<SelectionKind>;
pub type SelectionEvidence = context_source::Evidence<SelectionKind>;

impl RouteConsent {
    /// Only the native consent service may call this after a SelectedText grant.
    pub fn selected_text_grant(binding: RouteBinding) -> SelectionResult<Self> {
        Self::grant(binding)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SourceAdapter {
    TextEditPlainText,
    #[cfg(feature = "native-fixture")]
    SyntheticNativeField,
}

#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct SelectionBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct SelectionContextPreview {
    pub context_id: String,
    pub source_app: String,
    // Local display label only; never exported to the model as source_identity.
    pub document_label: String,
    pub captured_unix_ms: f64,
    pub age_ms: u32,
    pub selected_utf16_start: u32,
    pub selected_utf16_length: u32,
    pub bounds: Option<SelectionBounds>,
    pub truncated: bool,
    pub text: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSelection {
    pub(crate) text: String,
    pub(crate) source_app: String,
    pub(crate) document_label: String,
    pub(crate) selected_utf16_start: u32,
    pub(crate) selected_utf16_length: u32,
    pub(crate) bounds: Option<SelectionBounds>,
    pub(crate) truncated: bool,
}
impl Drop for NativeSelection {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.text.zeroize();
        self.document_label.zeroize();
    }
}
impl NativeSource for NativeSelection {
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
        (self.selected_utf16_start, self.selected_utf16_length)
    }
    fn bounds(&self) -> Option<[f64; 4]> {
        self.bounds.as_ref().map(|b| [b.x, b.y, b.width, b.height])
    }
    fn truncated(&self) -> bool {
        self.truncated
    }
}
impl ContextKind for SelectionKind {
    type Error = SelectionError;
    type Adapter = SourceAdapter;
    type Native = NativeSelection;
    type Preview = SelectionContextPreview;
    type Facts = ();
    const MAX_BYTES: usize = MAX_SELECTION_BYTES;
    const DEADLINE: Duration = SELECTION_DEADLINE;
    const FRESHNESS: Duration = SELECTION_FRESHNESS;
    const IDENTITY: &'static str = "selection";
    const SPAN: &'static str = "selected_utf16";
    /// A refresh reads whatever is selected now.
    fn bundle(adapter: SourceAdapter) -> &'static str {
        match adapter {
            SourceAdapter::TextEditPlainText => "com.apple.TextEdit",
            #[cfg(feature = "native-fixture")]
            SourceAdapter::SyntheticNativeField => "com.jargon.insertion-fixture",
        }
    }
    fn read(
        policy: &SourcePolicy,
        current: &dyn Fn() -> bool,
        proof: context_source::BrokerRead,
    ) -> SelectionResult<NativeSelection> {
        crate::native::capture_semantic_selection(policy, current, proof)
    }
    fn preview(
        id: &str,
        source: &NativeSelection,
        captured_unix_ms: f64,
        age_ms: u32,
    ) -> SelectionContextPreview {
        SelectionContextPreview {
            context_id: id.into(),
            source_app: source.source_app.clone(),
            document_label: source.document_label.clone(),
            captured_unix_ms,
            age_ms,
            selected_utf16_start: source.selected_utf16_start,
            selected_utf16_length: source.selected_utf16_length,
            bounds: source.bounds.clone(),
            truncated: source.truncated,
            text: source.text.clone(),
        }
    }
    fn facts(_: &NativeSelection) {}
}

#[cfg(all(test, target_os = "macos", feature = "native-fixture"))]
mod tests {
    use super::*;
    #[test]
    fn actual_cocoa_bounding_preserves_clusters_crlf_and_utf8_cap() {
        use std::ffi::{c_char, CStr, CString};
        extern "C" {
            fn jargon_context_bounded_fixture(text: *const c_char, cut: bool) -> *mut c_char;
            fn jargon_insertion_release_string(text: *mut c_char);
        }
        let run = |text: &str, cut: bool| {
            let input = CString::new(text).unwrap();
            let raw = unsafe { jargon_context_bounded_fixture(input.as_ptr(), cut) };
            assert!(!raw.is_null());
            let output = unsafe { CStr::from_ptr(raw) }.to_str().unwrap().to_string();
            unsafe { jargon_insertion_release_string(raw) };
            output
        };
        let exact = "  e\u{301} 👩🏽‍💻\r\nlast  ";
        assert_eq!(run(exact, false), exact);
        assert_eq!(run("prefix 👩🏽‍💻", true), "prefix ");
        let text = "👩🏽‍💻".repeat(2000);
        let output = run(&text, false);
        assert!(output.len() <= MAX_SELECTION_BYTES);
        assert!(text.starts_with(&output));
        assert_eq!(output.len() % "👩🏽‍💻".len(), 0);
    }
}
