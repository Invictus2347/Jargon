//! Renderer requests identify native plans; paths, executable pins and account facts stay native.
use crate::{dictation::DictationKey, invocation_context::InvocationView};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct InvocationSkillReview {
    pub id: String,
    pub name: String,
    pub body: String,
    pub model: String,
    pub source: String,
    pub expires_in_ms: u32,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct InvocationHostView {
    pub session: DictationKey,
    pub invocation: InvocationView,
    pub profile_path: Option<String>,
    pub executable_selected: bool,
    pub skill_review: Option<InvocationSkillReview>,
    pub notice: String,
}
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum InvocationHostCommand {
    Get {
        session: DictationKey,
    },
    CreateProfile {
        session: DictationKey,
    },
    ChooseExecutable {
        session: DictationKey,
    },
    ReviewSkill {
        session: DictationKey,
        plan_hash: String,
        model: String,
    },
    ConfirmSkill {
        session: DictationKey,
        review_id: String,
        allow_personal_account_use: bool,
        allow_read_only_scope: bool,
    },
    Run {
        session: DictationKey,
        plan_id: String,
    },
    Cancel {
        session: DictationKey,
        operation_id: String,
    },
    DenyApproval {
        session: DictationKey,
        operation_id: String,
        request_id: String,
    },
    Disconnect {
        session: DictationKey,
    },
}
impl InvocationHostCommand {
    pub fn session(&self) -> &DictationKey {
        match self {
            Self::Get { session }
            | Self::CreateProfile { session }
            | Self::ChooseExecutable { session }
            | Self::ReviewSkill { session, .. }
            | Self::ConfirmSkill { session, .. }
            | Self::Run { session, .. }
            | Self::Cancel { session, .. }
            | Self::DenyApproval { session, .. }
            | Self::Disconnect { session } => session,
        }
    }
}
