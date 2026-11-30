//! Native history wire contracts; generated TS/schema is owned by the exporter.
use jargon_vault::history::{HistoryPage, HistoryRecord, HistoryRevisionIdentity, HistoryStatus};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistorySelection {
    Original,
    Draft,
}
#[derive(Deserialize, Serialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum HistoryCommand {
    List {
        offset: u32,
        limit: u32,
    },
    Read {
        id: String,
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_generation: u64,
    },
    SaveSelected {
        session: HistoryRevisionIdentity,
        selection: HistorySelection,
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_generation: u64,
    },
    Delete {
        id: String,
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_generation: u64,
    },
    DeleteAll {
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_generation: u64,
    },
    ExportSelected {
        ids: Vec<String>,
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_generation: u64,
    },
    RestoreToReview {
        id: String,
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_generation: u64,
    },
    Dismiss {},
    Reopen {},
}
#[derive(Serialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryReply {
    Page {
        page: HistoryPage,
    },
    Record {
        record: HistoryRecord,
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        generation: u64,
    },
    Saved {
        id: String,
        status: HistoryStatus,
    },
    Changed {
        status: HistoryStatus,
    },
    Exported {
        #[schemars(range(max = 100u32))]
        count: u32,
    },
    Restored {},
    Cancelled {},
    Dismissed {},
    /// Effect already committed before a concurrent history-view dismissal.
    /// No content or stale status is returned; this is an outcome receipt.
    Committed {
        effect: HistoryEffect,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum HistoryEffect {
    Save,
    Delete,
    Export,
    Restore,
}
