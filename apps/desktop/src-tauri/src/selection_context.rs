//! Memory-only native selected-context state. Root owns revision creation and transport.
use crate::context_source::{ContextSource, Phase, ReplyFacts};
use crate::dictation::DictationKey;
use jargon_insertion::selection_context::{SelectionContextPreview, SelectionError, SelectionKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum SelectionContextCommand {
    Get { session: DictationKey },
    Capture { session: DictationKey },
    Refresh { session: DictationKey },
    Omit { session: DictationKey },
}
pub fn decode_selection_context_command(payload: &str) -> Result<SelectionContextCommand, String> {
    crate::json_payload::decode_bounded(
        payload,
        2048,
        "Selection request exceeds the limit.".into(),
        "Unsupported selection context request.".into(),
    )
}
#[derive(Clone, Copy, Serialize, JsonSchema, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SelectionContextPhase {
    Off,
    Capturing,
    Ready,
    Expired,
    Unavailable,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct SelectionContextView {
    pub sequence: u32,
    pub session: DictationKey,
    pub phase: SelectionContextPhase,
    pub preview: Option<SelectionContextPreview>,
    pub error: Option<SelectionError>,
    pub error_message: Option<String>,
}
impl From<Phase> for SelectionContextPhase {
    fn from(phase: Phase) -> Self {
        match phase {
            Phase::Off => Self::Off,
            Phase::Capturing => Self::Capturing,
            Phase::Ready => Self::Ready,
            Phase::Expired => Self::Expired,
            Phase::Unavailable => Self::Unavailable,
        }
    }
}
impl ContextSource for SelectionKind {
    type View = SelectionContextView;
    const METHOD: &'static str = "selected_text_ax";
    const SCOPE: jargon_compose::ContextScope = jargon_compose::ContextScope::Selection;
    const DRAFT_CHANGED: &'static str =
        "The draft changed. Refresh selection context or omit it in a new revision.";
    fn message(error: SelectionError) -> &'static str {
        error.message()
    }
    fn view(
        sequence: u32,
        session: DictationKey,
        phase: Phase,
        preview: Option<SelectionContextPreview>,
        error: Option<SelectionError>,
        error_message: Option<String>,
    ) -> SelectionContextView {
        SelectionContextView {
            sequence,
            session,
            phase: phase.into(),
            preview,
            error,
            error_message,
        }
    }
    /// A selection refresh reads whatever is selected now.
    fn refreshes_same_source() -> bool {
        false
    }
    /// Selected text carries no reply facts; the reply is grounded in the text alone.
    fn reply_facts(_: &()) -> ReplyFacts {
        (None, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(revision_id: u32) -> DictationKey {
        DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id,
        }
    }
    #[test]
    fn strict_commands_cannot_supply_context_text_mode_route_or_permission() {
        for kind in ["get", "capture", "refresh", "omit"] {
            let mut command = serde_json::json!({"kind":kind,"session":key(1)});
            assert!(decode_selection_context_command(&command.to_string()).is_ok());
            for (field, value) in [
                ("text", serde_json::json!("secret")),
                ("consent", serde_json::json!(true)),
                ("mode", serde_json::json!("jargonize")),
                ("origin", serde_json::json!("https://example.org")),
            ] {
                command[field] = value;
                assert!(decode_selection_context_command(&command.to_string()).is_err());
                command.as_object_mut().unwrap().remove(field);
            }
        }
        assert!(decode_selection_context_command(&"x".repeat(2049)).is_err());
    }
}

/// Renderer may approve only the exact native-selected connection it was shown.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct SelectionConnection {
    pub profile_id: String,
    pub model_revision: u32,
    pub origin: String,
    pub model: String,
    pub route: String,
    pub consent_revision: u32,
    pub connection_nonce: String,
    #[ts(type = "number")]
    pub settings_revision: u64,
}
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum SelectionHostCommand {
    Get {
        session: DictationKey,
    },
    Grant {
        session: DictationKey,
        connection: SelectionConnection,
    },
    Revoke {
        session: DictationKey,
    },
    Context {
        command: SelectionContextCommand,
    },
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct SelectionHostView {
    pub context: SelectionContextView,
    pub connection: Option<SelectionConnection>,
    pub consent_granted: bool,
    pub source_qualified: bool,
    pub unavailable_reason: Option<String>,
}
