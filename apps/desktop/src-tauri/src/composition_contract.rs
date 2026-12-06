//! Closed renderer contracts for native composition.
use crate::{composition_request::ComposeOptions, dictation::DictationKey};
use jargon_compose::{ModelResultV1, Validated};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct ReviewData {
    #[ts(type = "number")]
    pub settings_revision: u64,
    pub result: ModelResultV1,
    pub final_text: Option<String>,
    pub receipt: jargon_compose::ReviewReceipt,
    pub choices: Vec<(String, String)>,
    pub addition_spans: Vec<jargon_compose::AdditionSpan>,
}
impl From<Validated> for ReviewData {
    fn from(v: Validated) -> Self {
        Self {
            settings_revision: 0,
            result: v.result,
            final_text: v.final_text,
            receipt: v.receipt,
            choices: v.choices,
            addition_spans: v.addition_spans,
        }
    }
}
#[derive(Clone, Copy, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum CompositionPhase {
    Composing,
    AwaitingSend,
    Review,
    Failed,
    Cancelled,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct CompositionInput {
    pub copy_only: bool,
    pub profile: Option<crate::style_profiles::ProfileReceipt>,
    pub baseline: String,
    pub level: jargon_compose::Level,
    pub perspective: String,
    pub route: String,
    pub model: String,
    /// The request carries a screenshot of the window, so the result says so.
    pub screenshot: bool,
}
impl CompositionInput {
    pub fn from_request(
        request: &jargon_compose::ComposeRequestV1,
        route: String,
        model: String,
        screenshot: bool,
    ) -> Self {
        use jargon_compose::Perspective;
        Self {
            profile: None,
            copy_only: request.request.reply_task.is_some(),
            baseline: request.request.text.clone(),
            level: request.controls.level,
            perspective: match request.controls.perspective {
                Perspective::Auto => "auto",
                Perspective::SoftwareEngineer => "software engineer",
                Perspective::Founder => "founder",
                Perspective::WebDesigner => "designer",
                Perspective::Marketer => "marketer",
                Perspective::Physician => "physician",
                Perspective::Lawyer => "lawyer",
                Perspective::Researcher => "researcher",
                Perspective::ProductManager => "product manager",
                Perspective::Writer => "writer",
                Perspective::GameDeveloper => "game developer",
                Perspective::AgenticEngineer => "AI / agentic engineer",
                Perspective::SocialMediaCreator => "social media creator",
                Perspective::DataAnalyst => "data analyst",
                Perspective::DevopsEngineer => "DevOps / SRE",
                Perspective::AiVisualCreator => "AI image and video creator",
                Perspective::SecurityEngineer => "security engineer",
                Perspective::Custom => request
                    .controls
                    .custom_role
                    .as_ref()
                    .map_or("custom role", |role| role.name.as_str()),
            }
            .into(),
            route,
            model,
            screenshot,
        }
    }
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct CompositionView {
    pub remote_preview: Option<RemotePreview>,
    pub remote_error: Option<RemoteFailure>,
    pub session: DictationKey,
    pub sequence: u32,
    pub phase: CompositionPhase,
    pub review: Option<ReviewData>,
    pub error: Option<String>,
    pub input: Option<CompositionInput>,
    /// Hotkey rewrite: the result is delivered to the dictated app, not kept for review.
    pub auto_deliver: bool,
}
/// Which API a user-run loopback model server speaks.
#[derive(Clone, Copy, Default, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum LocalProtocol {
    /// llama.cpp's native server API.
    #[default]
    LlamaCpp,
    /// OpenAI-compatible `/v1`: Ollama, LM Studio and similar.
    Openai,
}
/// A local model app Jargon can start for the user, only on their click.
#[derive(Clone, Copy, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum LocalRuntimeId {
    Ollama,
    LmStudio,
}
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum CompositionCommand {
    Connection {},
    Connect {
        origin: String,
        model: String,
        output_tokens: u32,
        consent: bool,
        #[serde(default)]
        protocol: LocalProtocol,
    },
    /// Asks loopback model servers which models they offer. With no origin it
    /// tries the default Ollama and LM Studio addresses; only on explicit request.
    DiscoverLocal {
        origin: Option<String>,
    },
    /// Starts an installed Ollama (`ollama serve`) or LM Studio (`lms server start`).
    /// Sent only from the button the user clicks; nothing starts one on its own.
    StartLocalRuntime {
        runtime: LocalRuntimeId,
    },
    /// One minimal real request to the connected local model, timed.
    TestLocal {},
    Disconnect {},
    Get {
        session: DictationKey,
    },
    Compose {
        session: DictationKey,
        options: ComposeOptions,
        rewrite_expanded_prompt: bool,
    },
    Send {
        session: DictationKey,
        preview_id: String,
        /// Opt in to sending this provider's hotkey rewrites without asking.
        #[serde(default)]
        always_send: bool,
    },
    Retry {
        session: DictationKey,
    },
    Cancel {
        session: DictationKey,
    },
    UseResult {
        session: DictationKey,
        attempt_id: String,
        acknowledged: bool,
    },
    CopyResult {
        session: DictationKey,
        attempt_id: String,
        acknowledged: bool,
    },
    KeepOriginal {
        session: DictationKey,
    },
    Choose {
        session: DictationKey,
        choice_id: String,
    },
}

/// Safe exact-body view created only from a native prepared request.
#[derive(Clone, Serialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct RemotePreview {
    pub preview_id: String,
    pub origin: String,
    pub model: String,
    pub consent_revision: u32,
    pub included_classes: Vec<String>,
    pub wire_bytes: usize,
    pub conservative_input_tokens: u32,
    pub reserved_output_tokens: u32,
    pub exact_json: String,
    pub metadata_only: bool,
    pub image_metadata: Option<jargon_compose::ImageEvidenceV2>,
    pub image_token_count: Option<u32>,
}
impl From<jargon_direct_api::PayloadPreview> for RemotePreview {
    fn from(v: jargon_direct_api::PayloadPreview) -> Self {
        Self {
            preview_id: v.preview_id,
            origin: v.origin,
            model: v.model,
            consent_revision: v.consent_revision,
            included_classes: v
                .included_classes
                .into_iter()
                .map(|v| {
                    match v {
                        jargon_direct_api::DataClass::Request => "request",
                        jargon_direct_api::DataClass::Preferences => "preferences",
                        jargon_direct_api::DataClass::Definitions => "definitions",
                        jargon_direct_api::DataClass::Context => "context",
                        jargon_direct_api::DataClass::Capabilities => "capabilities",
                        jargon_direct_api::DataClass::Image => "image",
                    }
                    .into()
                })
                .collect(),
            wire_bytes: v.wire_bytes,
            conservative_input_tokens: v.conservative_input_tokens,
            reserved_output_tokens: v.reserved_output_tokens,
            exact_json: v.exact_json,
            metadata_only: v.metadata_only,
            image_metadata: v.image_metadata,
            image_token_count: v.image_token_count,
        }
    }
}
#[derive(Clone, Serialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFailure {
    pub code: String,
    pub request_may_have_been_received: bool,
    pub usage_may_have_been_charged: bool,
}
impl From<jargon_direct_api::Error> for RemoteFailure {
    fn from(e: jargon_direct_api::Error) -> Self {
        Self {
            code: serde_json::to_value(e.code)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_else(|| "state".into()),
            request_may_have_been_received: e.request_may_have_been_received,
            usage_may_have_been_charged: e.usage_may_have_been_charged,
        }
    }
}
#[cfg(test)]
mod local_protocol_tests {
    use super::*;
    #[test]
    fn a_connect_request_without_a_protocol_is_the_llama_cpp_one() {
        let old = r#"{"kind":"connect","origin":"http://127.0.0.1:8080","model":"m","output_tokens":512,"consent":true}"#;
        let CompositionCommand::Connect { protocol, .. } = serde_json::from_str(old).unwrap()
        else {
            panic!("connect")
        };
        assert!(matches!(protocol, LocalProtocol::LlamaCpp));
        let new = r#"{"kind":"connect","origin":"http://127.0.0.1:1234","model":"m","output_tokens":512,"consent":true,"protocol":"openai"}"#;
        assert!(matches!(
            serde_json::from_str(new),
            Ok(CompositionCommand::Connect {
                protocol: LocalProtocol::Openai,
                ..
            })
        ));
        assert!(serde_json::from_str::<CompositionCommand>(
            r#"{"kind":"discover_local","origin":null}"#
        )
        .is_ok());
        assert!(matches!(
            serde_json::from_str(r#"{"kind":"start_local_runtime","runtime":"lm_studio"}"#),
            Ok(CompositionCommand::StartLocalRuntime {
                runtime: LocalRuntimeId::LmStudio
            })
        ));
        assert!(serde_json::from_str::<CompositionCommand>(r#"{"kind":"test_local"}"#).is_ok());
        assert!(serde_json::from_str::<CompositionCommand>(
            r#"{"kind":"start_local_runtime","runtime":"/bin/sh"}"#
        )
        .is_err());
    }
}
