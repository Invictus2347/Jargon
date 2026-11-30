//! Memory-only native focused-visible-window context state. Root owns revision creation and transport.
use crate::context_source::{ContextSource, Phase, ReplyFacts};
use crate::dictation::DictationKey;
use jargon_insertion::window_context::{
    WindowContextPreview, WindowError, WindowFacts, WindowKind,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum WindowContextCommand {
    Get { session: DictationKey },
    Capture { session: DictationKey },
    Refresh { session: DictationKey },
    Omit { session: DictationKey },
}
pub fn decode_window_context_command(payload: &str) -> Result<WindowContextCommand, String> {
    crate::json_payload::decode_bounded(
        payload,
        2048,
        "Window request exceeds the limit.".into(),
        "Unsupported window context request.".into(),
    )
}
#[derive(Clone, Copy, Serialize, JsonSchema, TS, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowContextPhase {
    Off,
    Capturing,
    Ready,
    Expired,
    Unavailable,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct WindowContextView {
    pub sequence: u32,
    pub session: DictationKey,
    pub phase: WindowContextPhase,
    pub preview: Option<WindowContextPreview>,
    pub error: Option<WindowError>,
    pub error_message: Option<String>,
}
impl From<Phase> for WindowContextPhase {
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
impl ContextSource for WindowKind {
    type View = WindowContextView;
    const METHOD: &'static str = "window_ax";
    const SCOPE: jargon_compose::ContextScope = jargon_compose::ContextScope::ActiveWindow;
    const DRAFT_CHANGED: &'static str =
        "The draft changed. Refresh window context or omit it in a new revision.";
    fn message(error: WindowError) -> &'static str {
        error.message()
    }
    fn view(
        sequence: u32,
        session: DictationKey,
        phase: Phase,
        preview: Option<WindowContextPreview>,
        error: Option<WindowError>,
        error_message: Option<String>,
    ) -> WindowContextView {
        WindowContextView {
            sequence,
            session,
            phase: phase.into(),
            preview,
            error,
            error_message,
        }
    }
    /// A refresh re-reads the window the user chose, never whichever is in front now.
    fn refreshes_same_source() -> bool {
        true
    }
    fn reply_facts(facts: &WindowFacts) -> ReplyFacts {
        (
            facts.thread.as_ref().map(grounding_from_thread),
            facts.destination.as_ref().map(destination_from_facts),
        )
    }
}

/// The destination field in the closed shape the compose request validates.
pub fn destination_from_facts(
    facts: &jargon_insertion::destination::DestinationFacts,
) -> jargon_compose::DestinationContext {
    use jargon_compose::{DestinationFieldKind, DestinationSurface};
    use jargon_insertion::destination::{FieldKind, Surface};
    jargon_compose::DestinationContext {
        field_kind: match facts.kind {
            FieldKind::SearchBox => DestinationFieldKind::SearchBox,
            FieldKind::SingleLine => DestinationFieldKind::SingleLine,
            FieldKind::MultiLine => DestinationFieldKind::MultiLine,
            FieldKind::Unknown => DestinationFieldKind::Unknown,
        },
        surface: match facts.surface {
            Surface::Mail => DestinationSurface::Mail,
            Surface::Chat => DestinationSurface::Chat,
            Surface::Document => DestinationSurface::Document,
            Surface::Code => DestinationSurface::Code,
            Surface::Search => DestinationSurface::Search,
            Surface::Other => DestinationSurface::Other,
        },
        app: facts.app.clone(),
        field_label: facts.label.clone(),
        field_readable: facts.readable,
        caret_known: facts.caret_known,
        text_before_caret: facts.before.clone(),
        text_after_caret: facts.after.clone(),
        before_clipped: facts.before_clipped,
        after_clipped: facts.after_clipped,
    }
}

/// Native reply facts, in the closed shape the compose request validates against the
/// same text the model receives.
pub fn grounding_from_thread(
    thread: &jargon_insertion::thread_extract::ThreadFacts,
) -> jargon_compose::ReplyGrounding {
    use jargon_compose::{
        ReplyGrounding, ReplyGroundingSource, ReplyTargetBasis, ReplyTargetMessage,
        ThreadExcerptMessage, ThreadParticipant,
    };
    use jargon_insertion::thread_extract::{SourceKind, TargetBasis};
    let t = &thread.target;
    ReplyGrounding {
        source: match thread.source {
            SourceKind::Gmail => ReplyGroundingSource::Gmail,
            SourceKind::MailThread => ReplyGroundingSource::MailThread,
        },
        subject: thread.subject.clone(),
        user: thread.user.clone(),
        reply_target: ReplyTargetMessage {
            index: t.index,
            total: thread.total_messages,
            basis: match thread.basis {
                TargetBasis::FocusedMessage => ReplyTargetBasis::FocusedMessage,
                TargetBasis::ReplyBox => ReplyTargetBasis::ReplyBox,
                TargetBasis::LatestMessage => ReplyTargetBasis::LatestMessage,
            },
            sender_name: t.sender_name.clone(),
            sender_email: t.sender_email.clone(),
            sent: t.sent.clone(),
            recipients: t.recipients.clone(),
            from_user: t.from_user,
            collapsed: t.collapsed,
            body: t.body.clone(),
        },
        participants: thread
            .participants
            .iter()
            .map(|p| ThreadParticipant {
                name: p.name.clone(),
                email: p.email.clone(),
                is_user: p.is_user,
            })
            .collect(),
        thread_excerpt: thread
            .excerpt
            .iter()
            .map(|m| ThreadExcerptMessage {
                index: m.index,
                sender_name: m.sender_name.clone(),
                sender_email: m.sender_email.clone(),
                sent: m.sent.clone(),
                from_user: m.from_user,
                snippet: m.snippet.clone(),
            })
            .collect(),
        omitted_messages: thread.omitted_messages,
        complete: thread.complete,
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
            assert!(decode_window_context_command(&command.to_string()).is_ok());
            for (field, value) in [
                ("text", serde_json::json!("secret")),
                ("consent", serde_json::json!(true)),
                ("mode", serde_json::json!("jargonize")),
                ("origin", serde_json::json!("https://example.org")),
            ] {
                command[field] = value;
                assert!(decode_window_context_command(&command.to_string()).is_err());
                command.as_object_mut().unwrap().remove(field);
            }
        }
        assert!(decode_window_context_command(&"x".repeat(2049)).is_err());
    }
}

pub use crate::selection_context::SelectionConnection as WindowConnection;
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum WindowHostCommand {
    Get {
        session: DictationKey,
    },
    Grant {
        session: DictationKey,
        connection: WindowConnection,
    },
    Revoke {
        session: DictationKey,
    },
    Context {
        command: WindowContextCommand,
    },
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct WindowHostView {
    pub context: WindowContextView,
    pub connection: Option<WindowConnection>,
    pub consent_granted: bool,
    pub source_qualified: bool,
    pub unavailable_reason: Option<String>,
}
