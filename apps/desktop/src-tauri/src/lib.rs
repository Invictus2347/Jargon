//! Jargon-owned session authorities. Device effects live outside the domain.
pub mod auto_prompt;
#[cfg(test)]
mod command_eval;
pub mod commit;
pub mod composition_contract;
pub mod composition_guards;
pub mod composition_request;
pub mod context_source;
pub mod diagnostics;
pub mod dictation;
pub mod history_contract;
pub mod image_context;
pub mod image_native;
pub mod invocation_codex;
pub mod invocation_context;
pub mod invocation_contract;
pub mod json_payload;
pub mod model_capabilities;
#[cfg(target_os = "macos")]
pub mod native;
pub mod ocr_context;
pub mod ocr_contract;
pub mod ocr_native;
pub mod output;
pub mod personalization;
pub mod preparation;
pub mod recognition_controls;
pub mod reply;
pub mod screenshot;
pub mod selection_context;
pub mod session_entry;
pub mod style_profiles;
#[cfg(test)]
mod tests;
pub mod update_recovery;
pub mod window_context;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use ts_rs::TS;

pub const MAX_ENVELOPE_BYTES: usize = 1024;
pub const PRACTICE_ORIGINAL: &str =
    "Make the bottom bar stay visible while scrolling. Leave the rest unchanged.";
pub const RECOVERY_TTL_MS: f64 = 15.0 * 60.0 * 1000.0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub enum SchemaVersion {
    #[serde(rename = "1")]
    V1,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum PracticePhase {
    Idle,
    Practising,
    Processing,
    Ready,
    Cancelled,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct SessionKey {
    pub session_id: String,
    pub generation: u32,
    pub revision_id: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum OriginalSource {
    SyntheticPractice,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct OriginalV1 {
    pub text: String,
    pub source: OriginalSource,
    pub fixture_id: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct SessionSnapshotV1 {
    pub schema_version: SchemaVersion,
    pub scope: OriginalSource,
    pub session: Option<SessionKey>,
    pub generation: u32,
    pub event_sequence: u32,
    pub monotonic_time_ms: f64,
    pub phase: PracticePhase,
    pub original: Option<OriginalV1>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum PracticeCommandV1 {
    Begin { practice_consent: bool },
    Stop { session: SessionKey },
    Cancel { session: SessionKey },
    Dismiss {},
    GetSessionSnapshot {},
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CommandEnvelopeV1 {
    pub schema_version: SchemaVersion,
    pub command: PracticeCommandV1,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    MalformedCommand,
    OversizedCommand,
    ConsentRequired,
    SessionActive,
    StaleSession,
    InvalidTransition,
    AuthorityUnavailable,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
}
impl ApiError {
    pub fn new(code: ErrorCode) -> Self {
        let message = match code {
            ErrorCode::MalformedCommand => "This command is unsupported or malformed. Refresh the native snapshot and try again.",
            ErrorCode::OversizedCommand => "This command exceeds the Practice limit. Refresh the native snapshot.",
            ErrorCode::ConsentRequired => "Choose synthetic Practice before beginning.",
            ErrorCode::SessionActive => "A practice session already exists. Stop, cancel, or dismiss it first.",
            ErrorCode::StaleSession => "The session changed. Refresh the native snapshot before trying again.",
            ErrorCode::InvalidTransition => "This action is unavailable in the current session state.",
            ErrorCode::AuthorityUnavailable => "Native session authority is unavailable. Quit and reopen Jargon.",
        };
        Self {
            code,
            message: message.into(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ApiResponseV1 {
    Accepted { snapshot: SessionSnapshotV1 },
    Rejected { error: ApiError },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Began,
    Stopped,
    OriginalReady,
    Cancelled,
    Dismissed,
    PrivacyPurged,
    Expired,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct LifecycleEventV1 {
    pub schema_version: SchemaVersion,
    pub session_id: Option<String>,
    pub revision_id: Option<u32>,
    pub generation: u32,
    pub event_sequence: u32,
    pub monotonic_time_ms: f64,
    pub kind: EventKind,
    pub snapshot: SessionSnapshotV1,
}
#[derive(Debug, Clone)]
pub struct CompletionTicket(SessionKey);
pub struct Dispatch {
    pub snapshot: SessionSnapshotV1,
    pub event: Option<LifecycleEventV1>,
    pub pending: Option<CompletionTicket>,
}
pub struct Coordinator {
    snapshot: SessionSnapshotV1,
    started: Instant,
    completed_at: Option<f64>,
}
impl Default for Coordinator {
    fn default() -> Self {
        Self::new()
    }
}
impl Coordinator {
    pub fn new() -> Self {
        Self {
            snapshot: SessionSnapshotV1 {
                schema_version: SchemaVersion::V1,
                scope: OriginalSource::SyntheticPractice,
                session: None,
                generation: 0,
                event_sequence: 0,
                monotonic_time_ms: 0.0,
                phase: PracticePhase::Idle,
                original: None,
            },
            started: Instant::now(),
            completed_at: None,
        }
    }
    pub fn snapshot(&self) -> SessionSnapshotV1 {
        self.snapshot.clone()
    }
    fn elapsed(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }
    #[expect(
        clippy::expect_used,
        reason = "a process cannot emit 2^32 lifecycle events; reusing a number would break ordering"
    )]
    fn event(&mut self, kind: EventKind) -> LifecycleEventV1 {
        self.snapshot.event_sequence = self
            .snapshot
            .event_sequence
            .checked_add(1)
            .expect("event sequence exhausted");
        self.snapshot.monotonic_time_ms = self.elapsed();
        LifecycleEventV1 {
            schema_version: SchemaVersion::V1,
            session_id: self.snapshot.session.as_ref().map(|s| s.session_id.clone()),
            revision_id: self.snapshot.session.as_ref().map(|s| s.revision_id),
            generation: self.snapshot.generation,
            event_sequence: self.snapshot.event_sequence,
            monotonic_time_ms: self.snapshot.monotonic_time_ms,
            kind,
            snapshot: self.snapshot(),
        }
    }
    fn validate_key(&self, key: &SessionKey) -> Result<(), ApiError> {
        if self.snapshot.session.as_ref() != Some(key) || key.generation != self.snapshot.generation
        {
            Err(ApiError::new(ErrorCode::StaleSession))
        } else {
            Ok(())
        }
    }
    #[expect(
        clippy::expect_used,
        reason = "a process cannot start 2^32 sessions; wrapping would revive stale session keys"
    )]
    fn next_generation(&mut self) {
        self.snapshot.generation = self
            .snapshot
            .generation
            .checked_add(1)
            .expect("generation exhausted");
    }
    pub fn dispatch_json(&mut self, payload: &str) -> Result<Dispatch, ApiError> {
        let envelope: CommandEnvelopeV1 = crate::json_payload::decode_bounded(
            payload,
            MAX_ENVELOPE_BYTES,
            ApiError::new(ErrorCode::OversizedCommand),
            ApiError::new(ErrorCode::MalformedCommand),
        )?;
        self.dispatch(envelope.command)
    }
    pub fn dispatch(&mut self, command: PracticeCommandV1) -> Result<Dispatch, ApiError> {
        let mut pending = None;
        let kind = match command {
            PracticeCommandV1::GetSessionSnapshot {} => None,
            PracticeCommandV1::Begin { practice_consent } => {
                if !practice_consent {
                    return Err(ApiError::new(ErrorCode::ConsentRequired));
                }
                if !matches!(
                    self.snapshot.phase,
                    PracticePhase::Idle | PracticePhase::Cancelled
                ) {
                    return Err(ApiError::new(ErrorCode::SessionActive));
                }
                self.next_generation();
                self.snapshot.session = Some(SessionKey {
                    session_id: format!("practice-{}", self.snapshot.generation),
                    generation: self.snapshot.generation,
                    revision_id: 1,
                });
                self.snapshot.original = None;
                self.completed_at = None;
                self.snapshot.phase = PracticePhase::Practising;
                Some(EventKind::Began)
            }
            PracticeCommandV1::Stop { session } => {
                self.validate_key(&session)?;
                if self.snapshot.phase != PracticePhase::Practising {
                    return Err(ApiError::new(ErrorCode::InvalidTransition));
                }
                self.snapshot.phase = PracticePhase::Processing;
                pending = Some(CompletionTicket(session));
                Some(EventKind::Stopped)
            }
            PracticeCommandV1::Cancel { session } => {
                self.validate_key(&session)?;
                if !matches!(
                    self.snapshot.phase,
                    PracticePhase::Practising | PracticePhase::Processing | PracticePhase::Ready
                ) {
                    return Err(ApiError::new(ErrorCode::InvalidTransition));
                }
                self.next_generation();
                self.snapshot.original = None;
                self.completed_at = None;
                if let Some(session) = self.snapshot.session.as_mut() {
                    session.generation = self.snapshot.generation;
                }
                self.snapshot.phase = PracticePhase::Cancelled;
                Some(EventKind::Cancelled)
            }
            PracticeCommandV1::Dismiss {} => {
                return Ok(self.purge(EventKind::Dismissed));
            }
        };
        let event = kind.map(|kind| self.event(kind));
        Ok(Dispatch {
            snapshot: self.snapshot(),
            event,
            pending,
        })
    }
    pub fn complete(&mut self, ticket: CompletionTicket) -> Option<LifecycleEventV1> {
        if self.validate_key(&ticket.0).is_err() || self.snapshot.phase != PracticePhase::Processing
        {
            return None;
        }
        self.snapshot.original = Some(OriginalV1 {
            text: PRACTICE_ORIGINAL.into(),
            source: OriginalSource::SyntheticPractice,
            fixture_id: "JAR-SEED-001".into(),
        });
        self.snapshot.phase = PracticePhase::Ready;
        self.completed_at = Some(self.elapsed());
        Some(self.event(EventKind::OriginalReady))
    }
    pub fn purge(&mut self, kind: EventKind) -> Dispatch {
        let event =
            if self.snapshot.phase != PracticePhase::Idle || self.snapshot.original.is_some() {
                self.next_generation();
                self.snapshot.phase = PracticePhase::Idle;
                self.snapshot.original = None;
                self.snapshot.session = None;
                self.completed_at = None;
                Some(self.event(kind))
            } else {
                None
            };
        Dispatch {
            snapshot: self.snapshot(),
            event,
            pending: None,
        }
    }
    pub fn expire(&mut self) -> Option<LifecycleEventV1> {
        self.expire_at(self.elapsed())
    }
    fn expire_at(&mut self, now: f64) -> Option<LifecycleEventV1> {
        if self
            .completed_at
            .is_some_and(|at| now - at >= RECOVERY_TTL_MS)
        {
            self.purge(EventKind::Expired).event
        } else {
            None
        }
    }
}
