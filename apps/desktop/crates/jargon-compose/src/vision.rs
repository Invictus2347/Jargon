//! V2 carries only bounded image metadata. Native image bytes remain a separate attachment.
use crate::{ComposeRequestV1, DestinationContext, ReplyGrounding, ReplyStance};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ImageEvidenceV2 {
    pub image_id: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub byte_count: u32,
    pub preprocessing_revision: String,
    pub capability_profile_id: String,
    pub capability_profile_revision: u32,
    pub consent_revision: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ImageReplyTask {
    pub image_id: String,
    pub user_response_instruction: String,
    pub stance: ReplyStance,
    pub custom_stance: Option<String>,
    /// Native reading of the same window's text, when it was a mail thread and its text
    /// travels beside the screenshot as `window_ax` evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grounding: Option<ReplyGrounding>,
    /// Native reading of the focused field that will receive the result, when the paired
    /// window text exposed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<DestinationContext>,
}
#[derive(Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ComposeRequestV2 {
    pub text: ComposeRequestV1,
    pub image_evidence: Option<ImageEvidenceV2>,
    pub capability_profile_revision: u32,
    pub image_reply: Option<ImageReplyTask>,
}
impl ComposeRequestV2 {
    pub(crate) fn validate_image(&self) -> crate::Result<()> {
        if self.text.identity.schema_version != 2 || self.capability_profile_revision == 0 {
            return Err(crate::CompileError::InvalidInput);
        }
        let Some(image) = &self.image_evidence else {
            return if self.image_reply.is_some() {
                Err(crate::CompileError::InvalidInput)
            } else {
                Ok(())
            };
        };
        if uuid::Uuid::parse_str(&image.image_id).is_err()
            || image.mime != "image/png"
            || image.width == 0
            || image.height == 0
            || image.width > 2048
            || image.height > 2048
            || u64::from(image.width) * u64::from(image.height) > 2_000_000
            || image.byte_count == 0
            || image.byte_count > 4 * 1024 * 1024
            || !crate::text_bound(&image.preprocessing_revision, 128)
            || !crate::text_bound(&image.capability_profile_id, 128)
            || image.capability_profile_revision != self.capability_profile_revision
            || image.consent_revision != self.text.policy.consent_revision
            || self.text.evidence.iter().any(|e| e.id == image.image_id)
            || self.text.controls.literal
            || self.text.controls.mode != crate::Mode::Jargonize
            || (self.text.request.exact_code_phrase && !self.text.request.rewrite_expanded_prompt)
            || self.text.controls.capability_mode != crate::CapabilityMode::Off
            || !self.text.capabilities.is_empty()
            // A text reply task may travel beside the image (the screenshot of the window the
            // text was read from), but never together with the image's own reply task.
            || (self.text.request.reply_task.is_some() && self.image_reply.is_some())
        {
            return Err(crate::CompileError::InvalidInput);
        }
        if let Some(reply) = &self.image_reply {
            if reply.image_id != image.image_id
                || reply.user_response_instruction != self.text.request.text
                || self.text.request.intent != crate::Intent::FluentWriting
                || reply.stance == ReplyStance::Unspecified
            {
                return Err(crate::CompileError::InvalidInput);
            }
            match (&reply.stance, &reply.custom_stance) {
                (ReplyStance::Custom, Some(value))
                    if crate::text_bound(value, 2048) && !value.trim().is_empty() => {}
                (ReplyStance::Custom, _) => return Err(crate::CompileError::InvalidInput),
                (_, None) => {}
                _ => return Err(crate::CompileError::InvalidInput),
            }
            if let Some(destination) = &reply.destination {
                let paired = self.text.evidence.iter().any(|e| e.method == "window_ax");
                if !paired || destination.validate().is_err() {
                    return Err(crate::CompileError::InvalidInput);
                }
            }
            if let Some(grounding) = &reply.grounding {
                let mut sources = self
                    .text
                    .evidence
                    .iter()
                    .filter(|e| e.method == "window_ax");
                let valid = sources
                    .next()
                    .is_some_and(|source| grounding.validate(&source.text).is_ok())
                    && sources.next().is_none();
                if !valid {
                    return Err(crate::CompileError::InvalidInput);
                }
            }
        }
        Ok(())
    }
}
