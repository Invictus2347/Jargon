//! Renderer-visible output contracts; no native target proof or text hash crosses IPC.
use crate::dictation::DictationKey;
use jargon_insertion::{DestinationSummary, InsertionReceipt, SelectionPreview};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum OutputCommand {
    Get {
        session: DictationKey,
    },
    RequestPermission {},
    ChooseDestination {
        session: DictationKey,
    },
    PreviewSelection {
        session: DictationKey,
    },
    Prepare {
        session: DictationKey,
        replace_selection: bool,
    },
    Commit {
        session: DictationKey,
        token: String,
    },
    RestoreOriginal {
        session: DictationKey,
        operation_id: String,
    },
    ConfirmInserted {
        session: DictationKey,
        operation_id: String,
    },
    RestoreClipboard {
        session: DictationKey,
        operation_id: String,
        destination_checked: bool,
    },
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct OutputView {
    pub output_revision: u32,
    pub session: DictationKey,
    pub destination: Option<DestinationSummary>,
    pub selection_preview: Option<SelectionPreview>,
    pub receipt: Option<InsertionReceipt>,
    pub reason_message: String,
    pub permission_granted: bool,
    pub can_insert: bool,
}
