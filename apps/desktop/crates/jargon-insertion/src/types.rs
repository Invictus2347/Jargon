use schemars::JsonSchema;
use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    VerifiedInserted,
    AttemptedUnverified,
    NotInserted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum Verification {
    Readback,
    UserConfirmation,
    None,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum AdapterId {
    TextEditPlainText,
    SyntheticNativeField,
    Unsupported,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    DirectAccessibility,
    ClipboardPaste,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
#[repr(i32)]
pub enum Reason {
    None = 0,
    PermissionRequired = 1,
    TargetUnavailable = 2,
    UnsupportedTarget = 3,
    ExecutableTarget = 4,
    SecureField = 5,
    ReadOnly = 6,
    ProofIncomplete = 7,
    TargetChanged = 8,
    ProcessExited = 9,
    SelectionRequiresConsent = 10,
    AdapterUnqualified = 11,
    ClipboardUnsupported = 12,
    ClipboardChanged = 13,
    Busy = 14,
    CancelledBeforeDispatch = 15,
    AuthorizationRejected = 16,
    AlreadyDispatched = 17,
    TextUnsupported = 18,
    DispatchUnconfirmed = 19,
    ReadbackMismatch = 20,
    RecoveryUnavailable = 21,
    RecoveryChanged = 22,
    Expired = 23,
    NativeUnavailable = 24,
    ActivationFailed = 25,
}
impl Reason {
    pub(crate) fn from_native(value: i32) -> Self {
        match value {
            0 => Self::None,
            1 => Self::PermissionRequired,
            2 => Self::TargetUnavailable,
            3 => Self::UnsupportedTarget,
            4 => Self::ExecutableTarget,
            5 => Self::SecureField,
            6 => Self::ReadOnly,
            7 => Self::ProofIncomplete,
            8 => Self::TargetChanged,
            9 => Self::ProcessExited,
            10 => Self::SelectionRequiresConsent,
            11 => Self::AdapterUnqualified,
            12 => Self::ClipboardUnsupported,
            13 => Self::ClipboardChanged,
            14 => Self::Busy,
            15 => Self::CancelledBeforeDispatch,
            16 => Self::AuthorizationRejected,
            17 => Self::AlreadyDispatched,
            18 => Self::TextUnsupported,
            19 => Self::DispatchUnconfirmed,
            20 => Self::ReadbackMismatch,
            21 => Self::RecoveryUnavailable,
            22 => Self::RecoveryChanged,
            23 => Self::Expired,
            25 => Self::ActivationFailed,
            _ => Self::NativeUnavailable,
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::None=>"The intended field contains the inserted text.",
            Self::PermissionRequired=>"Enable Accessibility for supported insertion, or use Copy.",
            Self::TargetUnavailable=>"The destination is unavailable. Choose a destination or use Copy.",
            Self::UnsupportedTarget=>"This destination is Copy-only.",
            Self::ExecutableTarget=>"Command fields are Copy-only; pasted text can execute actions.",
            Self::SecureField=>"Secure fields are Copy-only.",
            Self::ReadOnly=>"The selected field is not editable. Choose a destination or use Copy.",
            Self::ProofIncomplete=>"The intended field could not be verified. Use Copy.",
            Self::TargetChanged=>"The destination or selection changed. Choose the destination again or use Copy.",
            Self::ProcessExited=>"The destination app closed or restarted. Choose it again or use Copy.",
            Self::SelectionRequiresConsent=>"Replacing selected text needs explicit approval.",
            Self::AdapterUnqualified=>"Insertion into this field is not available yet. Use Copy.",
            Self::ClipboardUnsupported=>"The current clipboard cannot be preserved completely. Use explicit Copy instead.",
            Self::ClipboardChanged=>"The clipboard changed. Your newer copy was preserved; use Copy if needed.",
            Self::Busy=>"An insertion is already in progress.",
            Self::CancelledBeforeDispatch=>"Cancelled before insertion.",
            Self::AuthorizationRejected=>"This draft's insertion approval is no longer valid.",
            Self::AlreadyDispatched=>"This insertion has already been attempted. Check the destination before copying.",
            Self::TextUnsupported=>"This text exceeds the supported insertion limits. Use a smaller selection.",
            Self::DispatchUnconfirmed | Self::ReadbackMismatch=>"Insertion is unconfirmed. Check the destination; Jargon will not retry automatically.",
            Self::RecoveryUnavailable | Self::RecoveryChanged=>"The inserted range can no longer be safely restored. Copy Original for manual repair.",
            Self::Expired=>"This insertion proof expired. Choose the destination again or use Copy.",
            Self::NativeUnavailable=>"Native insertion is unavailable. Use Copy.",
            Self::ActivationFailed=>"The intended destination could not be focused safely. Use Copy.",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertIntent {
    CaretOnly,
    ReplaceSelectionExplicitly,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusIntent {
    RequireCurrentTarget,
    ReturnToRecordedTargetExplicitly,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthorizationDecision {
    Authorized,
    Cancelled,
    Rejected,
}

/// Native qualification evidence, supplied by reviewed application policy, never a renderer toggle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qualification {
    pub adapter: AdapterId,
    pub strategy: Strategy,
    pub app_version: String,
    pub macos_build: String,
    pub evidence_id: String,
}
#[derive(Debug, Clone, Serialize, JsonSchema, TS)]
pub struct DestinationSummary {
    pub adapter: AdapterId,
    pub display_name: &'static str,
    pub qualified: bool,
    pub selection_replacement_required: bool,
    pub reason: Reason,
}
#[derive(Debug, Clone, Serialize, JsonSchema, TS)]
pub struct InsertionReceipt {
    pub operation_id: String,
    pub outcome: Outcome,
    pub reason: Reason,
    pub adapter: AdapterId,
    pub strategy: Strategy,
    pub verification: Verification,
    pub clipboard_restored: Option<bool>,
    pub clipboard_recovery_available: bool,
    pub original_recovery_available: bool,
}

#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct SelectionPreview {
    pub text: String,
    pub truncated: bool,
    #[ts(type = "number")]
    pub selected_utf16_length: u64,
}
#[derive(Debug, Clone)]
pub struct QualificationContext {
    pub adapter: AdapterId,
    pub app_version: String,
    pub macos_build: String,
    pub direct_supported: bool,
}
