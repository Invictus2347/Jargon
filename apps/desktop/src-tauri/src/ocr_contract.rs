use crate::{dictation::DictationSnapshot, ocr_context::OcrView};
use schemars::JsonSchema;
use serde::Serialize;
use ts_rs::TS;
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct OcrHostView {
    pub snapshot: DictationSnapshot,
    pub view: OcrView,
    pub requested: bool,
    pub armed: bool,
    pub source_qualified: bool,
    pub notice: String,
}
