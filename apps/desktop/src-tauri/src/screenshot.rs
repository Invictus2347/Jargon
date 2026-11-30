//! Closed native screenshot controls: renderer can name handles and a crop, never image bytes or paths.
use crate::{
    dictation::{DictationKey, DictationSnapshot},
    image_context::{ImagePreview, PixelCrop},
    model_capabilities::ModelBinding,
};
use jargon_compose::ReplyStance;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ImageGrant {
    pub image_id: String,
    pub profile_id: String,
    pub profile_revision: u32,
    pub binding: ModelBinding,
    pub consent_revision: u32,
    pub permission_revision: u32,
    pub generation: u32,
}
#[derive(Serialize, JsonSchema, TS)]
pub struct ScreenshotView {
    pub snapshot: DictationSnapshot,
    pub preview: Option<ImagePreview>,
    pub grant_proposal: Option<ImageGrant>,
    pub consent_granted: bool,
    pub requested: bool,
    pub notice: String,
    pub reply_stance: Option<ReplyStance>,
}
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum ScreenshotCommand {
    Get {
        session: DictationKey,
    },
    PreviewBytes {
        session: DictationKey,
        image_id: String,
    },
    Crop {
        session: DictationKey,
        image_id: String,
        crop: PixelCrop,
    },
    ConfirmPreview {
        session: DictationKey,
        image_id: String,
    },
    GrantImage {
        session: DictationKey,
        grant: ImageGrant,
    },
    SetReplyStance {
        session: DictationKey,
        stance: ReplyStance,
        custom: Option<String>,
    },
    Analyze {
        session: DictationKey,
    },
    Revoke {
        session: DictationKey,
    },
    Omit {
        session: DictationKey,
    },
}
impl ScreenshotCommand {
    pub fn session(&self) -> &DictationKey {
        match self {
            Self::Get { session }
            | Self::PreviewBytes { session, .. }
            | Self::Crop { session, .. }
            | Self::ConfirmPreview { session, .. }
            | Self::GrantImage { session, .. }
            | Self::SetReplyStance { session, .. }
            | Self::Analyze { session }
            | Self::Revoke { session }
            | Self::Omit { session } => session,
        }
    }
}
