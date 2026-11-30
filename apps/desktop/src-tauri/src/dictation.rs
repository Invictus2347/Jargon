//! Native authority for real dictation. No microphone, provider or UI side effects.
use jargon_vault::history::{
    CompletedHistoryRevision, HistoryRevisionIdentity, HistoryRevisionKind, HistorySource,
    RestoredHistoryDraft,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum DictationPhase {
    Idle,
    RequestingPermission,
    LoadingModel,
    Arming,
    Recording,
    Transcribing,
    Ready,
    Cancelled,
    Failed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum DictationSource {
    CapturedSpeech,
    SelectedCodePhrase,
    RestoredHistory,
    // Auto Prompt: text selected in another app, never captured speech.
    Selection,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DictationKey {
    pub session_id: String,
    pub generation: u32,
    pub revision_id: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DictationFault {
    pub code: String,
    pub message: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct MappingSummary {
    pub applied_count: u32,
    pub version_ids: Vec<String>,
    pub requires_review: bool,
    pub notice: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DictationSnapshot {
    pub schema_version: u8,
    pub session: Option<DictationKey>,
    pub generation: u32,
    pub event_sequence: u32,
    pub monotonic_time_ms: f64,
    pub phase: DictationPhase,
    pub model_id: Option<String>,
    pub source: Option<DictationSource>,
    pub original: Option<String>,
    pub draft: Option<String>,
    pub error: Option<DictationFault>,
    pub retry_available: bool,
    pub mapping_summary: Option<MappingSummary>,
    /// Native entry receipt for this session; absent for ordinary selected-mode starts.
    #[serde(default)]
    pub mode_entry: Option<crate::session_entry::ModeEntry>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum DictationCommand {
    Snapshot {},
    Start {
        device_id: Option<String>,
        #[serde(default)]
        literal: bool,
    },
    Stop {
        session: DictationKey,
    },
    Retry {
        session: DictationKey,
    },
    Cancel {
        session: DictationKey,
    },
    Dismiss {},
    EditDraft {
        session: DictationKey,
        text: String,
    },
    CopyDraft {
        session: DictationKey,
    },
    CopyOriginal {
        session: DictationKey,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct DictationEnvelope {
    pub schema_version: u8,
    pub command: DictationCommand,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum DictationReply {
    Accepted { snapshot: DictationSnapshot },
    Rejected { error: DictationFault },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CaptureMeter {
    pub session: DictationKey,
    pub level: f32,
    pub peak: f32,
    pub clipping: bool,
    pub elapsed_ms: f64,
    pub sample_timestamp_ms: f64,
    pub sequence: f64,
}
pub const MAX_DICTATION_BYTES: usize = 64 * 1024;
pub const TRANSCRIPT_TTL_MS: f64 = 15.0 * 60.0 * 1000.0;
pub fn fault(code: &str, message: &str) -> DictationFault {
    DictationFault {
        code: code.into(),
        message: message.into(),
    }
}
pub fn decode(payload: &str) -> Result<DictationCommand, DictationFault> {
    let envelope: DictationEnvelope = crate::json_payload::decode_bounded(
        payload,
        MAX_DICTATION_BYTES + 1024,
        fault("too_large", "The request is too large."),
        fault(
            "invalid_request",
            "This dictation request is not supported.",
        ),
    )?;
    if envelope.schema_version != 2 {
        return Err(fault(
            "unsupported_version",
            "Please reopen Jargon after updating.",
        ));
    }
    if let DictationCommand::EditDraft { text, .. } = &envelope.command {
        if text.len() > MAX_DICTATION_BYTES {
            return Err(fault(
                "too_large",
                "The draft exceeds the supported text limit.",
            ));
        }
    }
    Ok(envelope.command)
}
// Native-only provenance is never hydrated from a renderer snapshot. Original
// metadata stays immutable while the current draft obtains a fresh revision.
#[derive(Clone)]
struct RevisionProvenance {
    identity: HistoryRevisionIdentity,
    source: HistorySource,
    kind: HistoryRevisionKind,
    parent: Option<HistoryRevisionIdentity>,
    restored_from: Option<String>,
    completed_at_ms: Option<u64>,
    /// The model request this text came from carried a window screenshot.
    screenshot: bool,
}
fn wall_completion_ms() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}
fn history_identity(key: &DictationKey) -> HistoryRevisionIdentity {
    HistoryRevisionIdentity {
        session_id: key.session_id.clone(),
        generation: key.generation,
        revision_id: key.revision_id,
    }
}
pub struct DictationCoordinator {
    state: DictationSnapshot,
    clock: Instant,
    completed_at: Option<f64>,
    original_revision: Option<RevisionProvenance>,
    draft_revision: Option<RevisionProvenance>,
    /// A stop asked for before the microphone was live; honoured at Recording.
    stop_deferred: bool,
}
/// What a stop request did. A stop is never an error for the current session:
/// asking early is remembered, and asking after capture ended has nothing to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopRequest {
    /// Capture was live: the session is now Transcribing.
    Now,
    /// The microphone is still starting: stop as soon as it is recording.
    Deferred,
    /// Nothing is capturing (already stopping, finished, failed or cancelled).
    NotCapturing,
}
impl Default for DictationCoordinator {
    fn default() -> Self {
        Self::new()
    }
}
impl DictationCoordinator {
    pub fn new() -> Self {
        Self {
            state: DictationSnapshot {
                schema_version: 2,
                session: None,
                generation: 0,
                event_sequence: 0,
                monotonic_time_ms: 0.0,
                phase: DictationPhase::Idle,
                model_id: None,
                source: None,
                original: None,
                draft: None,
                error: None,
                retry_available: false,
                mapping_summary: None,
                mode_entry: None,
            },
            clock: Instant::now(),
            completed_at: None,
            original_revision: None,
            draft_revision: None,
            stop_deferred: false,
        }
    }
    pub fn snapshot(&self) -> DictationSnapshot {
        self.state.clone()
    }
    /// Only the native start router supplies an entry; the renderer cannot set it.
    pub fn set_mode_entry(
        &mut self,
        key: &DictationKey,
        entry: Option<crate::session_entry::ModeEntry>,
    ) -> Result<(), DictationFault> {
        self.require(key)?;
        self.state.mode_entry = entry;
        self.changed();
        Ok(())
    }
    pub fn commit_if_generation<T>(
        &self,
        generation: u32,
        operation: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        if self.state.generation != generation {
            return Err("Operation cancelled because the session changed.".into());
        }
        operation()
    }
    pub fn is_current(&self, key: &DictationKey) -> bool {
        self.state.session.as_ref() == Some(key) && self.state.generation == key.generation
    }
    pub fn is_busy(&self) -> bool {
        matches!(
            self.state.phase,
            DictationPhase::RequestingPermission
                | DictationPhase::LoadingModel
                | DictationPhase::Arming
                | DictationPhase::Recording
                | DictationPhase::Transcribing
        )
    }
    fn require(&self, key: &DictationKey) -> Result<(), DictationFault> {
        if self.is_current(key) {
            Ok(())
        } else {
            Err(fault(
                "stale_session",
                "The session changed. Your current text has been preserved.",
            ))
        }
    }
    /// The session the caller just validated or created.
    fn current_key(&self) -> Result<DictationKey, DictationFault> {
        self.state.session.clone().ok_or_else(|| {
            fault(
                "stale_session",
                "The session changed. Your current text has been preserved.",
            )
        })
    }
    /// The provenance `replace_draft` just wrote.
    fn replaced(&mut self) -> Result<&mut RevisionProvenance, DictationFault> {
        self.draft_revision
            .as_mut()
            .ok_or_else(|| fault("not_ready", "Native revision provenance is unavailable."))
    }
    fn changed(&mut self) {
        self.state.event_sequence = self.state.event_sequence.saturating_add(1);
        self.state.monotonic_time_ms = self.clock.elapsed().as_secs_f64() * 1000.0;
    }
    fn invalidate(&mut self) -> Result<(), DictationFault> {
        self.state.generation = self.state.generation.checked_add(1).ok_or_else(|| {
            fault(
                "restart_required",
                "Please restart Jargon to begin another session.",
            )
        })?;
        self.state.mode_entry = None;
        Ok(())
    }
    pub fn begin(
        &mut self,
        session_id: String,
        model_id: String,
    ) -> Result<DictationKey, DictationFault> {
        if self.is_busy() {
            return Err(fault(
                "session_active",
                "A recording or transcription is already active.",
            ));
        }
        // A parked draft never blocks a new recording (functional by default).
        // The host keeps the superseded text retrievable: see `superseded_text`.
        self.invalidate()?;
        self.stop_deferred = false;
        let key = DictationKey {
            session_id,
            generation: self.state.generation,
            revision_id: 1,
        };
        self.state.session = Some(key.clone());
        self.state.model_id = Some(model_id);
        self.state.source = Some(DictationSource::CapturedSpeech);
        self.state.phase = DictationPhase::RequestingPermission;
        self.state.original = None;
        self.state.mapping_summary = None;
        self.state.draft = None;
        self.state.error = None;
        self.state.retry_available = false;
        self.completed_at = None;
        self.original_revision = None;
        self.draft_revision = None;
        self.changed();
        Ok(key)
    }
    pub fn loading(&mut self, key: &DictationKey) -> bool {
        if !self.is_current(key) || self.state.phase != DictationPhase::RequestingPermission {
            return false;
        }
        self.state.phase = DictationPhase::LoadingModel;
        self.changed();
        true
    }
    pub fn arming(&mut self, key: &DictationKey) -> bool {
        if !self.is_current(key) || self.state.phase != DictationPhase::LoadingModel {
            return false;
        }
        self.state.phase = DictationPhase::Arming;
        self.changed();
        true
    }
    pub fn recording(&mut self, key: &DictationKey) -> bool {
        if !self.is_current(key) || self.state.phase != DictationPhase::Arming {
            return false;
        }
        self.state.phase = DictationPhase::Recording;
        self.changed();
        true
    }
    pub fn stop(&mut self, key: &DictationKey) -> Result<(), DictationFault> {
        self.require(key)?;
        if self.state.phase != DictationPhase::Recording {
            return Err(fault(
                "not_recording",
                "Wait until the microphone is ready, or cancel this session.",
            ));
        }
        self.state.phase = DictationPhase::Transcribing;
        self.stop_deferred = false;
        self.changed();
        Ok(())
    }
    /// Stop that cannot dead-end: releasing the shortcut (or pressing Stop) while
    /// the microphone is still starting must not discard the session, and must
    /// not be refused. The caller stops capture on `Now`, and calls
    /// `take_deferred_stop` once the session reaches Recording.
    pub fn request_stop(&mut self, key: &DictationKey) -> Result<StopRequest, DictationFault> {
        self.require(key)?;
        match self.state.phase {
            DictationPhase::Recording => self.stop(key).map(|()| StopRequest::Now),
            DictationPhase::RequestingPermission
            | DictationPhase::LoadingModel
            | DictationPhase::Arming => {
                self.stop_deferred = true;
                Ok(StopRequest::Deferred)
            }
            _ => Ok(StopRequest::NotCapturing),
        }
    }
    /// True once, when a stop was requested before this session was recording.
    pub fn take_deferred_stop(&mut self, key: &DictationKey) -> bool {
        self.is_current(key)
            && self.state.phase == DictationPhase::Recording
            && std::mem::take(&mut self.stop_deferred)
    }
    /// The draft a new recording is about to replace, if there is one to keep.
    pub fn superseded_text(&self) -> Option<String> {
        (self.state.phase == DictationPhase::Ready)
            .then(|| self.state.draft.clone())
            .flatten()
            .filter(|text| !text.is_empty())
    }
    pub fn complete(&mut self, key: &DictationKey, text: String) -> bool {
        self.complete_from(key, text, HistorySource::CapturedSpeech)
    }
    fn complete_from(&mut self, key: &DictationKey, text: String, source: HistorySource) -> bool {
        if !self.is_current(key) || self.state.phase != DictationPhase::Transcribing {
            return false;
        }
        if text.trim().is_empty() {
            return self.fail(
                key,
                fault(
                    "no_speech",
                    "No speech was recognized. Check the microphone and try again.",
                ),
            );
        }
        if text.len() > MAX_DICTATION_BYTES {
            return self.fail(
                key,
                fault(
                    "transcript_too_large",
                    "The recognition result exceeded the text limit. Nothing was inserted.",
                ),
            );
        }
        let provenance = RevisionProvenance {
            identity: history_identity(key),
            source,
            kind: HistoryRevisionKind::Original,
            parent: None,
            restored_from: None,
            completed_at_ms: wall_completion_ms(),
            screenshot: false,
        };
        self.original_revision = Some(provenance.clone());
        self.draft_revision = Some(provenance);
        self.state.original = Some(text.clone());
        self.state.draft = Some(text);
        self.state.phase = DictationPhase::Ready;
        self.state.error = None;
        self.state.retry_available = false;
        self.completed_at = Some(self.clock.elapsed().as_secs_f64() * 1000.0);
        self.changed();
        true
    }
    /// Auto Prompt: text the user selected in another app becomes the Original of
    /// a Ready session, labelled `Selection`, never a fake ASR completion. Personal
    /// mappings (when supplied) become the draft exactly as after recognition.
    pub fn begin_selected_text(
        &mut self,
        session_id: String,
        text: String,
        mapped: Option<(String, MappingSummary)>,
    ) -> Result<DictationKey, DictationFault> {
        if text.trim().is_empty() || text.len() > MAX_DICTATION_BYTES {
            return Err(fault(
                "selection_limit",
                "The selected text is empty or exceeds the supported limit.",
            ));
        }
        let key = self.begin(session_id, String::new())?;
        self.state.model_id = None;
        self.state.source = Some(DictationSource::Selection);
        self.state.phase = DictationPhase::Transcribing;
        if !self.complete_from(&key, text, HistorySource::Selection) {
            return Err(fault(
                "not_ready",
                "The selected text could not be prepared.",
            ));
        }
        if let Some((draft, summary)) = mapped {
            if draft.len() <= MAX_DICTATION_BYTES {
                if self.state.original.as_ref() != Some(&draft) {
                    self.replace_draft(&key, draft, HistoryRevisionKind::Mapped)?;
                }
                self.state.mapping_summary = Some(summary);
                self.changed();
            }
        }
        self.current_key()
    }
    /// A Library selection creates a reviewed text session, never a fake ASR
    /// completion. It cannot replace any pending recording or nonempty draft.
    pub fn begin_selected_phrase(
        &mut self,
        expected_generation: u32,
        session_id: String,
        trigger: String,
        body: String,
        summary: MappingSummary,
    ) -> Result<DictationKey, DictationFault> {
        if self.state.generation != expected_generation {
            return Err(fault(
                "stale_session",
                "The session changed while opening the code phrase. Nothing was prepared.",
            ));
        }
        if self.state.phase == DictationPhase::Ready {
            return Err(fault(
                "review_pending",
                "Dismiss the current draft before choosing a code phrase.",
            ));
        }
        if trigger.is_empty()
            || trigger.len() > MAX_DICTATION_BYTES
            || body.len() > MAX_DICTATION_BYTES
        {
            return Err(fault(
                "phrase_limit",
                "The selected code phrase exceeds the supported limit.",
            ));
        }
        let key = self.begin(session_id, String::new())?;
        self.state.model_id = None;
        self.state.source = Some(DictationSource::SelectedCodePhrase);
        // The trigger remains the displayed Original, but is not a completed text
        // revision. The separately selected expansion owns its own identity.
        let mut key = key;
        key.revision_id += 1;
        self.state.session = Some(key.clone());
        let provenance = RevisionProvenance {
            identity: history_identity(&key),
            source: HistorySource::SelectedCodePhrase,
            kind: HistoryRevisionKind::ExactExpansion,
            parent: None,
            restored_from: None,
            completed_at_ms: wall_completion_ms(),
            screenshot: false,
        };
        self.original_revision = Some(provenance.clone());
        self.draft_revision = Some(provenance);
        self.state.original = Some(trigger);
        self.state.draft = Some(body);
        self.state.mapping_summary = Some(summary);
        self.state.phase = DictationPhase::Ready;
        self.completed_at = Some(self.clock.elapsed().as_secs_f64() * 1000.0);
        self.changed();
        Ok(key)
    }
    pub fn complete_mapped(
        &mut self,
        key: &DictationKey,
        original: String,
        draft: String,
        summary: MappingSummary,
    ) -> bool {
        if draft.len() > MAX_DICTATION_BYTES {
            if self.complete(key, original) && self.state.phase == DictationPhase::Ready {
                self.state.mapping_summary = Some(MappingSummary {
                    applied_count: 0,
                    version_ids: vec![],
                    requires_review: true,
                    notice: Some("Your mappings exceeded the text limit. No mappings were applied; Original is preserved. Shorten the recording or expansion before trying again.".into()),
                });
                self.changed();
            }
            // False means no mapped result was accepted; the host must not keep
            // its expansion ledger as authority for this Original-only draft.
            return false;
        }
        if !self.complete(key, original) || self.state.phase != DictationPhase::Ready {
            return false;
        }
        if self.state.original.as_ref() != Some(&draft)
            && self
                .replace_draft(key, draft, HistoryRevisionKind::Mapped)
                .is_err()
        {
            return false;
        }
        self.state.mapping_summary = Some(summary);
        self.changed();
        true
    }
    pub fn set_mapping_summary(&mut self, summary: MappingSummary) {
        self.state.mapping_summary = Some(summary);
        self.changed();
    }
    pub fn report_error(&mut self, error: DictationFault) {
        if !self.is_busy() {
            self.state.error = Some(error);
            self.changed();
        }
    }
    pub fn fail(&mut self, key: &DictationKey, error: DictationFault) -> bool {
        if !self.is_current(key) || !self.is_busy() {
            return false;
        }
        self.state.phase = DictationPhase::Failed;
        self.state.error = Some(error);
        self.stop_deferred = false;
        self.changed();
        true
    }
    pub fn cancel(&mut self, key: &DictationKey) -> Result<(), DictationFault> {
        self.require(key)?;
        self.invalidate()?;
        self.stop_deferred = false;
        self.state.phase = DictationPhase::Cancelled;
        self.state.original = None;
        self.state.mapping_summary = None;
        self.state.draft = None;
        self.state.error = None;
        self.state.retry_available = false;
        self.completed_at = None;
        self.original_revision = None;
        self.draft_revision = None;
        self.changed();
        Ok(())
    }
    pub fn dismiss(&mut self) -> Result<(), DictationFault> {
        self.invalidate()?;
        self.stop_deferred = false;
        self.state.session = None;
        self.state.model_id = None;
        self.state.source = None;
        self.state.phase = DictationPhase::Idle;
        self.state.original = None;
        self.state.mapping_summary = None;
        self.state.draft = None;
        self.state.error = None;
        self.state.retry_available = false;
        self.completed_at = None;
        self.original_revision = None;
        self.draft_revision = None;
        self.changed();
        Ok(())
    }
    pub fn set_retry_available(&mut self, available: bool) {
        if self.state.retry_available != available {
            self.state.retry_available = available;
            self.changed();
        }
    }
    pub fn retry(&mut self, key: &DictationKey) -> Result<DictationKey, DictationFault> {
        self.require(key)?;
        if self.state.phase != DictationPhase::Failed || !self.state.retry_available {
            return Err(fault(
                "retry_expired",
                "This recording is no longer available. Start a new recording.",
            ));
        }
        let mut next = key.clone();
        next.revision_id = next
            .revision_id
            .checked_add(1)
            .ok_or_else(|| fault("restart_required", "Please restart Jargon."))?;
        self.state.session = Some(next.clone());
        self.state.phase = DictationPhase::Transcribing;
        self.state.error = None;
        self.state.retry_available = false;
        self.changed();
        Ok(next)
    }
    /// An edit keeps the screenshot mark of the draft it edits: its text still came from that
    /// request.
    pub fn edit(&mut self, key: &DictationKey, text: String) -> Result<(), DictationFault> {
        let screenshot = self.draft_revision.as_ref().is_some_and(|r| r.screenshot);
        self.replace_draft(key, text, HistoryRevisionKind::UserEdit)?;
        self.replaced()?.screenshot = screenshot;
        Ok(())
    }
    /// Source context changes input authority without pretending the user edited text.
    pub fn revise_context(&mut self, key: &DictationKey) -> Result<DictationKey, DictationFault> {
        self.require(key)?;
        let text = self.text(key, false)?;
        let parent = self
            .draft_revision
            .as_ref()
            .ok_or_else(|| fault("not_ready", "Native revision provenance is unavailable."))?
            .identity
            .clone();
        let summary = self.state.mapping_summary.clone();
        self.replace_draft(key, text, HistoryRevisionKind::ContextChanged)?;
        self.replaced()?.parent = Some(parent);
        self.state.mapping_summary = summary;
        self.current_key()
    }
    /// An explicit mapping-settings change creates a new deterministic baseline.
    /// Original and its identity remain unchanged.
    pub fn apply_mapping_baseline(
        &mut self,
        key: &DictationKey,
        text: String,
    ) -> Result<(), DictationFault> {
        self.replace_draft(key, text, HistoryRevisionKind::Mapped)
    }
    /// Explicit cleanup retains the immediately preceding draft as its parent.
    pub fn apply_cleanup(
        &mut self,
        key: &DictationKey,
        text: String,
    ) -> Result<(), DictationFault> {
        self.require(key)?;
        let parent = self
            .draft_revision
            .as_ref()
            .ok_or_else(|| fault("not_ready", "Native revision provenance is unavailable."))?
            .identity
            .clone();
        self.replace_draft(key, text, HistoryRevisionKind::Cleaned)?;
        self.replaced()?.parent = Some(parent);
        Ok(())
    }
    /// `screenshot`: the model request that produced this text carried a window screenshot.
    pub fn apply_composed(
        &mut self,
        key: &DictationKey,
        text: String,
        screenshot: bool,
    ) -> Result<(), DictationFault> {
        self.replace_draft(key, text, HistoryRevisionKind::Proposed)?;
        self.replaced()?.screenshot = screenshot;
        Ok(())
    }
    /// An edit of a proposal still descends from the request that produced it.
    pub fn edit_proposed(
        &mut self,
        key: &DictationKey,
        text: String,
    ) -> Result<(), DictationFault> {
        let screenshot = self.draft_revision.as_ref().is_some_and(|r| r.screenshot);
        self.apply_composed(key, text, screenshot)
    }
    pub fn apply_exact_expansion(
        &mut self,
        key: &DictationKey,
        text: String,
    ) -> Result<(), DictationFault> {
        self.replace_draft(key, text, HistoryRevisionKind::ExactExpansion)
    }
    pub fn complete_exact_expansion(
        &mut self,
        key: &DictationKey,
        original: String,
        draft: String,
        summary: MappingSummary,
    ) -> bool {
        let exact = summary.applied_count > 0;
        if !self.complete_mapped(key, original, draft, summary) {
            return false;
        }
        if exact
            && self
                .draft_revision
                .as_ref()
                .is_some_and(|r| r.kind == HistoryRevisionKind::Original)
        {
            let summary = self.state.mapping_summary.clone();
            debug_assert!(
                self.state.draft.is_some(),
                "a completed mapping leaves a draft"
            );
            let Some(draft) = self.state.draft.clone() else {
                return false;
            };
            if self.apply_exact_expansion(key, draft).is_err() {
                return false;
            }
            self.state.mapping_summary = summary;
        }
        if let Some(revision) = self.draft_revision.as_mut() {
            if exact && revision.kind == HistoryRevisionKind::Mapped {
                revision.kind = HistoryRevisionKind::ExactExpansion;
            }
        }
        true
    }
    fn replace_draft(
        &mut self,
        key: &DictationKey,
        text: String,
        kind: HistoryRevisionKind,
    ) -> Result<(), DictationFault> {
        self.require(key)?;
        if self.state.phase != DictationPhase::Ready {
            return Err(fault(
                "not_ready",
                "Wait for the transcript before editing.",
            ));
        }
        if text.len() > MAX_DICTATION_BYTES {
            return Err(fault("too_large", "The draft is too long."));
        }
        let original = self
            .original_revision
            .as_ref()
            .ok_or_else(|| fault("not_ready", "Native revision provenance is unavailable."))?;
        if kind == HistoryRevisionKind::ExactExpansion
            && original.source != HistorySource::CapturedSpeech
        {
            return Err(fault(
                "invalid_source",
                "Only a captured code phrase can be expanded in this review.",
            ));
        }
        let next = key.revision_id.checked_add(1).ok_or_else(|| {
            fault(
                "restart_required",
                "Please copy your draft and restart Jargon.",
            )
        })?;
        let session = self.state.session.as_mut().ok_or_else(|| {
            fault(
                "stale_session",
                "The session changed. Your current text has been preserved.",
            )
        })?;
        session.revision_id = next;
        let identity = history_identity(session);
        self.draft_revision = Some(RevisionProvenance {
            identity,
            source: original.source,
            kind,
            parent: Some(original.identity.clone()),
            restored_from: original.restored_from.clone(),
            completed_at_ms: wall_completion_ms(),
            screenshot: false,
        });
        self.state.draft = Some(text);
        self.state.mapping_summary = None;
        self.changed();
        Ok(())
    }
    /// Native source identity for provenance consumers. This does not imply
    /// that displayed Original text (such as a selected phrase label) is eligible
    /// for history saving; history_revision applies that separate rule.
    pub fn original_revision_identity(
        &self,
        key: &DictationKey,
    ) -> Result<HistoryRevisionIdentity, DictationFault> {
        self.require(key)?;
        if self.state.phase != DictationPhase::Ready {
            return Err(fault("not_ready", "There is no completed source revision."));
        }
        self.original_revision
            .as_ref()
            .map(|revision| revision.identity.clone())
            .ok_or_else(|| fault("not_ready", "Native revision provenance is unavailable."))
    }
    /// Resolve only from the current native Ready revision. Save time is never
    /// substituted for the original completion time, and stale keys cannot save.
    pub fn history_revision(
        &self,
        key: &DictationKey,
        original: bool,
    ) -> Result<CompletedHistoryRevision, DictationFault> {
        let text = self.text(key, original)?;
        if original && self.state.source == Some(DictationSource::SelectedCodePhrase) {
            return Err(fault(
                "not_history_text",
                "The code phrase trigger is a label. Save its prepared draft instead.",
            ));
        }
        let metadata = if original {
            &self.original_revision
        } else {
            &self.draft_revision
        };
        let metadata = metadata
            .as_ref()
            .ok_or_else(|| fault("not_ready", "Native revision provenance is unavailable."))?;
        let completed_at_ms = metadata.completed_at_ms.ok_or_else(|| {
            fault(
                "clock_unavailable",
                "The native completion time is unavailable.",
            )
        })?;
        Ok(CompletedHistoryRevision {
            identity: metadata.identity.clone(),
            source: metadata.source,
            revision_kind: metadata.kind,
            source_revision: metadata.parent.clone(),
            restored_from_history_id: metadata.restored_from.clone(),
            completed_at_ms,
            screenshot: metadata.screenshot,
            text,
        })
    }
    /// Prepare saved text in a fresh review only. This method has no device,
    /// model, mapping, insertion, or command execution side effects.
    pub fn begin_history_review(
        &mut self,
        expected_generation: u32,
        session_id: String,
        restored: RestoredHistoryDraft,
    ) -> Result<DictationKey, DictationFault> {
        if self.state.generation != expected_generation {
            return Err(fault(
                "stale_session",
                "The session changed. Saved text was not restored.",
            ));
        }
        if self.state.phase == DictationPhase::Ready {
            return Err(fault(
                "review_pending",
                "Dismiss the current draft before restoring saved text.",
            ));
        }
        if restored.text.is_empty()
            || restored.text.len() > MAX_DICTATION_BYTES
            || restored.text.contains('\0')
        {
            return Err(fault(
                "history_limit",
                "Saved text exceeds the supported limit.",
            ));
        }
        let key = self.begin(session_id, String::new())?;
        let provenance = RevisionProvenance {
            identity: history_identity(&key),
            source: HistorySource::RestoredHistory,
            kind: HistoryRevisionKind::Restored,
            parent: Some(restored.source_revision),
            restored_from: Some(restored.history_id),
            completed_at_ms: wall_completion_ms(),
            screenshot: false,
        };
        self.original_revision = Some(provenance.clone());
        self.draft_revision = Some(provenance);
        self.state.model_id = None;
        self.state.source = Some(DictationSource::RestoredHistory);
        self.state.original = Some(restored.text.clone());
        self.state.draft = Some(restored.text);
        self.state.phase = DictationPhase::Ready;
        self.completed_at = Some(self.clock.elapsed().as_secs_f64() * 1000.0);
        self.changed();
        Ok(key)
    }
    pub fn text(&self, key: &DictationKey, original: bool) -> Result<String, DictationFault> {
        self.require(key)?;
        if self.state.phase != DictationPhase::Ready {
            return Err(fault(
                "not_ready",
                "There is no completed transcript to copy.",
            ));
        }
        let text = if original {
            &self.state.original
        } else {
            &self.state.draft
        };
        text.clone()
            .ok_or_else(|| fault("not_ready", "There is no transcript to copy."))
    }
    pub fn expire(&mut self) -> bool {
        if self
            .completed_at
            .is_some_and(|at| self.clock.elapsed().as_secs_f64() * 1000.0 - at >= TRANSCRIPT_TTL_MS)
        {
            self.dismiss().is_ok()
        } else {
            false
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn ready_mapped() -> (DictationCoordinator, DictationKey) {
        let mut c = DictationCoordinator::new();
        let key = c
            .begin(uuid::Uuid::new_v4().to_string(), "parakeet".into())
            .unwrap();
        c.loading(&key);
        c.arming(&key);
        c.recording(&key);
        c.stop(&key).unwrap();
        assert!(c.complete_mapped(
            &key,
            "original".into(),
            "mapped".into(),
            MappingSummary {
                applied_count: 1,
                version_ids: vec![],
                requires_review: false,
                notice: None,
            }
        ));
        let current = c.snapshot().session.unwrap();
        (c, current)
    }
    #[test]
    fn native_history_keeps_original_identity_time_and_proposed_edit_lineage() {
        let (mut c, key) = ready_mapped();
        let original = c.history_revision(&key, true).unwrap();
        let mapped = c.history_revision(&key, false).unwrap();
        assert_eq!(original.identity.revision_id, 1);
        assert_eq!(mapped.identity.revision_id, 2);
        assert_eq!(mapped.revision_kind, HistoryRevisionKind::Mapped);
        assert_eq!(mapped.source_revision, Some(original.identity.clone()));
        assert!(original.completed_at_ms > 0);
        c.apply_composed(&key, "proposed".into(), false).unwrap();
        assert!(c.history_revision(&key, false).is_err());
        let key = c.snapshot().session.unwrap();
        let proposed = c.history_revision(&key, false).unwrap();
        assert_eq!(proposed.revision_kind, HistoryRevisionKind::Proposed);
        assert_eq!(proposed.source_revision, Some(original.identity.clone()));
        let preserved = c.history_revision(&key, true).unwrap();
        assert_eq!(preserved.identity, original.identity);
        assert_eq!(preserved.completed_at_ms, original.completed_at_ms);
        assert_eq!(preserved.text, "original");
        c.edit(&key, "edited".into()).unwrap();
        let edited = c
            .history_revision(&c.snapshot().session.unwrap(), false)
            .unwrap();
        assert_eq!(edited.revision_kind, HistoryRevisionKind::UserEdit);
        assert_eq!(edited.source_revision, Some(original.identity));
        c.dismiss().unwrap();
        assert!(c.original_revision.is_none() && c.draft_revision.is_none());
        assert!(c.history_revision(&key, false).is_err());
    }
    #[test]
    fn a_proposal_from_a_request_with_a_screenshot_is_saved_with_that_mark() {
        let (mut c, key) = ready_mapped();
        assert!(!c.history_revision(&key, false).unwrap().screenshot);
        c.apply_composed(&key, "proposed".into(), true).unwrap();
        let key = c.snapshot().session.unwrap();
        let proposed = c.history_revision(&key, false).unwrap();
        assert!(proposed.screenshot);
        // The original dictation was never sent with one.
        assert!(!c.history_revision(&key, true).unwrap().screenshot);
        c.edit(&key, "edited".into()).unwrap();
        let key = c.snapshot().session.unwrap();
        assert!(c.history_revision(&key, false).unwrap().screenshot);
        // A later proposal without one carries no mark.
        c.apply_composed(&key, "again".into(), false).unwrap();
        let key = c.snapshot().session.unwrap();
        assert!(!c.history_revision(&key, false).unwrap().screenshot);
    }
    #[test]
    fn selected_phrase_history_is_the_expansion_not_its_label() {
        let mut c = DictationCoordinator::new();
        let key = c
            .begin_selected_phrase(
                0,
                uuid::Uuid::new_v4().to_string(),
                "Friday".into(),
                "body".into(),
                MappingSummary {
                    applied_count: 1,
                    version_ids: vec![],
                    requires_review: true,
                    notice: None,
                },
            )
            .unwrap();
        assert_eq!(c.text(&key, true).unwrap(), "Friday");
        assert!(c.history_revision(&key, true).is_err());
        let source_identity = c.original_revision_identity(&key).unwrap();
        let exact = c.history_revision(&key, false).unwrap();
        assert_eq!(source_identity, exact.identity);
        assert_eq!(exact.identity.revision_id, 2);
        assert_eq!(exact.source, HistorySource::SelectedCodePhrase);
        assert_eq!(exact.revision_kind, HistoryRevisionKind::ExactExpansion);
        assert!(exact.source_revision.is_none());
        c.edit(&key, "edited body".into()).unwrap();
        let edit = c
            .history_revision(&c.snapshot().session.unwrap(), false)
            .unwrap();
        assert_eq!(edit.source_revision, Some(exact.identity));
        assert_eq!(edit.source, HistorySource::SelectedCodePhrase);
        let current = c.snapshot().session.unwrap();
        assert_eq!(
            c.original_revision_identity(&current).unwrap(),
            source_identity
        );
        assert!(c.original_revision_identity(&key).is_err());
        assert!(c.history_revision(&current, true).is_err());
    }
    #[test]
    fn restored_history_is_a_fresh_plain_review_with_origin_and_no_execution() {
        let mut c = DictationCoordinator::new();
        let source = HistoryRevisionIdentity {
            session_id: uuid::Uuid::new_v4().to_string(),
            generation: 4,
            revision_id: 2,
        };
        let history_id = uuid::Uuid::new_v4().to_string();
        let restored = RestoredHistoryDraft {
            text: "Friday - run no command".into(),
            history_id: history_id.clone(),
            source_revision: source.clone(),
            source_kind: HistoryRevisionKind::ExactExpansion,
        };
        let key = c
            .begin_history_review(0, uuid::Uuid::new_v4().to_string(), restored.clone())
            .unwrap();
        assert_eq!(c.snapshot().phase, DictationPhase::Ready);
        assert_eq!(c.snapshot().source, Some(DictationSource::RestoredHistory));
        assert!(c.snapshot().model_id.is_none() && c.snapshot().mapping_summary.is_none());
        let revision = c.history_revision(&key, false).unwrap();
        assert_eq!(revision.source_revision, Some(source));
        assert_eq!(revision.restored_from_history_id, Some(history_id.clone()));
        assert_eq!(revision.revision_kind, HistoryRevisionKind::Restored);
        assert!(c
            .begin_history_review(
                key.generation,
                uuid::Uuid::new_v4().to_string(),
                restored.clone()
            )
            .is_err());
        c.edit(&key, String::new()).unwrap();
        assert!(c
            .begin_history_review(
                key.generation,
                uuid::Uuid::new_v4().to_string(),
                restored.clone()
            )
            .is_err());
        c.dismiss().unwrap();
        assert!(c
            .begin_history_review(
                key.generation,
                uuid::Uuid::new_v4().to_string(),
                restored.clone()
            )
            .is_err());
        let key = c
            .begin_history_review(
                c.snapshot().generation,
                uuid::Uuid::new_v4().to_string(),
                restored,
            )
            .unwrap();
        c.apply_composed(&key, "new proposal".into(), false)
            .unwrap();
        let edited = c
            .history_revision(&c.snapshot().session.unwrap(), false)
            .unwrap();
        assert_eq!(edited.source, HistorySource::RestoredHistory);
        assert_eq!(edited.revision_kind, HistoryRevisionKind::Proposed);
        assert_eq!(edited.restored_from_history_id, Some(history_id));
        assert_eq!(edited.source_revision.unwrap().session_id, key.session_id);
    }
    #[test]
    fn spoken_exact_expansion_retains_captured_speech_parent() {
        let mut c = DictationCoordinator::new();
        let key = c
            .begin(uuid::Uuid::new_v4().to_string(), "parakeet".into())
            .unwrap();
        c.loading(&key);
        c.arming(&key);
        c.recording(&key);
        c.stop(&key).unwrap();
        assert!(c.complete_exact_expansion(
            &key,
            "Friday".into(),
            "body".into(),
            MappingSummary {
                applied_count: 1,
                version_ids: vec![],
                requires_review: true,
                notice: None
            }
        ));
        let key = c.snapshot().session.unwrap();
        let exact = c.history_revision(&key, false).unwrap();
        assert_eq!(exact.source, HistorySource::CapturedSpeech);
        assert_eq!(exact.revision_kind, HistoryRevisionKind::ExactExpansion);
        assert_eq!(
            exact.source_revision,
            Some(c.history_revision(&key, true).unwrap().identity)
        );
        c.apply_exact_expansion(&key, "chosen body".into()).unwrap();
        let chosen = c
            .history_revision(&c.snapshot().session.unwrap(), false)
            .unwrap();
        assert_eq!(chosen.revision_kind, HistoryRevisionKind::ExactExpansion);
        assert_eq!(chosen.source_revision, exact.source_revision);
    }
    #[test]
    fn mapped_draft_preserves_original_and_purge_removes_receipt() {
        let mut c = DictationCoordinator::new();
        let key = c.begin("mapping-test".into(), "parakeet".into()).unwrap();
        c.loading(&key);
        c.arming(&key);
        c.recording(&key);
        c.stop(&key).unwrap();
        let summary = MappingSummary {
            applied_count: 1,
            version_ids: vec!["version-id".into()],
            requires_review: false,
            notice: None,
        };
        assert!(c.complete_mapped(
            &key,
            "call avery".into(),
            "call Avery Lindqvist".into(),
            summary
        ));
        assert_eq!(c.snapshot().original.as_deref(), Some("call avery"));
        assert_eq!(c.snapshot().draft.as_deref(), Some("call Avery Lindqvist"));
        assert_eq!(c.snapshot().mapping_summary.unwrap().applied_count, 1);
        c.dismiss().unwrap();
        assert!(c.snapshot().mapping_summary.is_none());
        assert!(c.snapshot().original.is_none());
    }
    #[test]
    fn durable_commit_rechecks_generation_after_preparation() {
        let mut c = DictationCoordinator::new();
        let accepted = c.snapshot().generation;
        c.dismiss().unwrap();
        let mut committed = false;
        assert!(c
            .commit_if_generation(accepted, || {
                committed = true;
                Ok(())
            })
            .is_err());
        assert!(!committed);
        c.commit_if_generation(c.snapshot().generation, || {
            committed = true;
            Ok(())
        })
        .unwrap();
        assert!(committed);
    }
    #[test]
    fn selected_phrase_has_explicit_origin_and_cannot_replace_pending_text() {
        let mut c = DictationCoordinator::new();
        let summary = MappingSummary {
            applied_count: 1,
            version_ids: vec!["v".into()],
            requires_review: true,
            notice: None,
        };
        let key = c
            .begin_selected_phrase(
                0,
                "selected".into(),
                "Friday".into(),
                "Saved body".into(),
                summary.clone(),
            )
            .unwrap();
        let snapshot = c.snapshot();
        assert_eq!(snapshot.source, Some(DictationSource::SelectedCodePhrase));
        assert_eq!(snapshot.model_id, None);
        assert_eq!(snapshot.phase, DictationPhase::Ready);
        assert!(c
            .begin_selected_phrase(
                key.generation,
                "overwrite".into(),
                "other".into(),
                "bad".into(),
                summary
            )
            .is_err());
        c.edit(&key, "Edited body".into()).unwrap();
        assert_eq!(c.snapshot().original.as_deref(), Some("Friday"));
        assert!(c.text(&key, false).is_err());
        c.dismiss().unwrap();
        assert!(c.snapshot().source.is_none());
    }
    #[test]
    fn selected_phrase_cannot_repopulate_after_purge_or_replace_an_empty_ready_draft() {
        let mut c = DictationCoordinator::new();
        let summary = MappingSummary {
            applied_count: 1,
            version_ids: vec![],
            requires_review: true,
            notice: None,
        };
        let generation = c.snapshot().generation;
        c.dismiss().unwrap();
        assert!(c
            .begin_selected_phrase(
                generation,
                "late".into(),
                "trigger".into(),
                "body".into(),
                summary.clone()
            )
            .is_err());
        assert!(c.snapshot().draft.is_none());
        let key = c
            .begin_selected_phrase(
                c.snapshot().generation,
                "fresh".into(),
                "trigger".into(),
                "body".into(),
                summary.clone(),
            )
            .unwrap();
        c.edit(&key, String::new()).unwrap();
        assert!(c
            .begin_selected_phrase(
                key.generation,
                "replace-empty".into(),
                "trigger".into(),
                "bad".into(),
                summary
            )
            .is_err());
        assert_eq!(c.snapshot().draft.as_deref(), Some(""));
    }
    #[test]
    fn oversized_mapping_preserves_original_with_visible_unapplied_receipt() {
        let mut c = DictationCoordinator::new();
        let key = c.begin("large".into(), "parakeet".into()).unwrap();
        c.loading(&key);
        c.arming(&key);
        c.recording(&key);
        c.stop(&key).unwrap();
        assert!(!c.complete_mapped(
            &key,
            "short".into(),
            "x".repeat(MAX_DICTATION_BYTES + 1),
            MappingSummary {
                applied_count: 1,
                version_ids: vec!["large-version".into()],
                requires_review: false,
                notice: None,
            }
        ));
        let snapshot = c.snapshot();
        assert_eq!(snapshot.original.as_deref(), Some("short"));
        assert_eq!(snapshot.draft, snapshot.original);
        let summary = snapshot.mapping_summary.unwrap();
        assert_eq!(summary.applied_count, 0);
        assert!(summary.version_ids.is_empty());
        assert!(summary.requires_review);
        assert!(summary.notice.unwrap().contains("exceeded the text limit"));
    }
    #[test]
    fn first_sample_ack_and_stop_order_are_authoritative() {
        let mut d = DictationCoordinator::new();
        let k = d.begin("session-a".into(), "parakeet".into()).unwrap();
        assert_eq!(d.snapshot().phase, DictationPhase::RequestingPermission);
        assert!(d.loading(&k));
        assert!(d.arming(&k));
        assert!(d.stop(&k).is_err());
        assert!(d.recording(&k));
        d.stop(&k).unwrap();
        assert!(d.complete(&k, "Actual words".into()));
        assert_eq!(d.snapshot().original.as_deref(), Some("Actual words"));
        assert!(!d.complete(&k, "duplicate".into()));
    }
    #[test]
    fn cancellation_drops_late_audio_and_recognizer_results() {
        let mut d = DictationCoordinator::new();
        let k = d.begin("a".into(), "p".into()).unwrap();
        d.loading(&k);
        d.arming(&k);
        d.recording(&k);
        d.stop(&k).unwrap();
        d.cancel(&k).unwrap();
        assert!(!d.complete(&k, "late".into()));
        assert!(!d.recording(&k));
        let newer = d.begin("b".into(), "p".into()).unwrap();
        assert!(newer.generation > k.generation);
        assert!(!d.fail(&k, fault("late", "old failure")));
        assert!(d.is_current(&newer));
    }
    #[test]
    fn editing_preserves_original_and_invalidates_stale_revisions() {
        let mut d = DictationCoordinator::new();
        let k = d.begin("a".into(), "p".into()).unwrap();
        d.loading(&k);
        d.arming(&k);
        d.recording(&k);
        d.stop(&k).unwrap();
        d.complete(&k, "original".into());
        d.edit(&k, "edited".into()).unwrap();
        assert_eq!(d.snapshot().original.as_deref(), Some("original"));
        assert!(d.text(&k, false).is_err());
        let latest = d.snapshot().session.unwrap();
        assert_eq!(d.text(&latest, false).unwrap(), "edited");
        // A parked draft does not block the next recording; the host keeps it.
        assert_eq!(d.superseded_text().as_deref(), Some("edited"));
        assert!(d.begin("b".into(), "p".into()).is_ok());
    }
    #[test]
    fn retry_has_fresh_revision_and_old_completion_cannot_replace_it() {
        let mut d = DictationCoordinator::new();
        let old = d.begin("retry-test".into(), "parakeet".into()).unwrap();
        d.loading(&old);
        d.arming(&old);
        d.recording(&old);
        d.stop(&old).unwrap();
        d.fail(&old, fault("timeout", "Timed out"));
        d.set_retry_available(true);
        let new = d.retry(&old).unwrap();
        assert_eq!(new.revision_id, old.revision_id + 1);
        assert!(d.original_revision_identity(&new).is_err());
        assert!(!d.complete(&old, "late old text".into()));
        assert!(d.complete(&new, "retried text".into()));
        assert!(!d.snapshot().retry_available);
        let identity = d.original_revision_identity(&new).unwrap();
        assert_eq!(identity.revision_id, 2);
        assert_eq!(identity, d.history_revision(&new, true).unwrap().identity);
        assert!(d.original_revision_identity(&old).is_err());
        d.edit(&new, "edited after retry".into()).unwrap();
        let current = d.snapshot().session.unwrap();
        assert_eq!(d.original_revision_identity(&current).unwrap(), identity);
        assert!(d.original_revision_identity(&new).is_err());
        d.dismiss().unwrap();
        assert!(d.original_revision_identity(&current).is_err());
    }
    #[test]
    fn explicit_mapping_rebase_has_own_identity_and_preserves_original() {
        let mut d = DictationCoordinator::new();
        let key = d.begin("rebase".into(), "p".into()).unwrap();
        d.loading(&key);
        d.arming(&key);
        d.recording(&key);
        d.stop(&key).unwrap();
        d.complete(&key, "ETA is uncertain".into());
        let original = d.history_revision(&key, true).unwrap();
        d.apply_mapping_baseline(&key, "Estimated arrival is uncertain".into())
            .unwrap();
        let mapped_key = d.snapshot().session.unwrap();
        let mapped = d.history_revision(&mapped_key, false).unwrap();
        assert_eq!(mapped.identity.revision_id, key.revision_id + 1);
        assert_eq!(mapped.revision_kind, HistoryRevisionKind::Mapped);
        assert_eq!(mapped.source_revision, Some(original.identity.clone()));
        let preserved = d.history_revision(&mapped_key, true).unwrap();
        assert_eq!(preserved.identity, original.identity);
        assert_eq!(preserved.text, original.text);
        assert_eq!(preserved.completed_at_ms, original.completed_at_ms);
        assert!(d.apply_mapping_baseline(&key, "stale".into()).is_err());
        d.apply_mapping_baseline(&mapped_key, original.text.clone())
            .unwrap();
        let raw_key = d.snapshot().session.unwrap();
        assert_eq!(d.text(&raw_key, false).unwrap(), original.text);
        assert_eq!(
            d.original_revision_identity(&raw_key).unwrap(),
            original.identity
        );
    }
    #[test]
    fn context_revision_preserves_text_original_and_immediate_parent() {
        let mut d = DictationCoordinator::new();
        let key = d.begin("context".into(), "p".into()).unwrap();
        assert!(d.revise_context(&key).is_err());
        d.loading(&key);
        d.arming(&key);
        d.recording(&key);
        d.stop(&key).unwrap();
        d.complete(&key, "original".into());
        let original = d.history_revision(&key, true).unwrap();
        d.edit(&key, "draft".into()).unwrap();
        let edited = d.snapshot().session.unwrap();
        let before = d.history_revision(&edited, false).unwrap();
        let next = d.revise_context(&edited).unwrap();
        assert_eq!(next.revision_id, edited.revision_id + 1);
        assert!(d.revise_context(&edited).is_err());
        let after = d.history_revision(&next, false).unwrap();
        assert_eq!(after.text, before.text);
        assert_eq!(after.revision_kind, HistoryRevisionKind::ContextChanged);
        assert_eq!(after.source_revision, Some(before.identity));
        assert_eq!(
            d.history_revision(&next, true).unwrap().identity,
            original.identity
        );
        assert_eq!(
            d.history_revision(&next, true).unwrap().completed_at_ms,
            original.completed_at_ms
        );
        assert_eq!(d.history_revision(&next, true).unwrap().text, original.text);
    }
    #[test]
    fn silent_result_is_an_explicit_failure_and_cancel_clears_retry() {
        let mut d = DictationCoordinator::new();
        let key = d.begin("no-speech".into(), "parakeet".into()).unwrap();
        d.loading(&key);
        d.arming(&key);
        d.recording(&key);
        d.stop(&key).unwrap();
        d.complete(&key, "  ".into());
        assert_eq!(d.snapshot().error.unwrap().code, "no_speech");
        assert!(d.snapshot().original.is_none());
        d.set_retry_available(true);
        d.cancel(&key).unwrap();
        assert!(!d.snapshot().retry_available);
        assert!(d.retry(&key).is_err());
    }
    #[test]
    fn strict_decoder_rejects_unknown_and_spoofed_fields() {
        for input in [
            r#"{"schema_version":2,"command":{"kind":"snapshot","extra":true}}"#,
            r#"{"schema_version":99,"command":{"kind":"snapshot"}}"#,
            r#"{"schema_version":2,"command":{"kind":"start","device_id":null,"generation":4}}"#,
        ] {
            assert!(decode(input).is_err());
        }
    }
    fn ready(text: &str) -> (DictationCoordinator, DictationKey) {
        let mut d = DictationCoordinator::new();
        let k = d.begin("ready".into(), "p".into()).unwrap();
        d.loading(&k);
        d.arming(&k);
        d.recording(&k);
        d.stop(&k).unwrap();
        assert!(d.complete(&k, text.into()));
        (d, k)
    }
    /// The shortcut must always work: a parked draft is superseded, not a wall.
    #[test]
    fn new_recording_supersedes_a_parked_draft_and_reports_its_text() {
        let (mut d, old) = ready("first thought");
        d.edit(&old, "first thought, edited".into()).unwrap();
        assert_eq!(
            d.superseded_text().as_deref(),
            Some("first thought, edited")
        );
        let next = d.begin("next".into(), "p".into()).unwrap();
        assert!(next.generation > old.generation);
        let snapshot = d.snapshot();
        assert_eq!(snapshot.phase, DictationPhase::RequestingPermission);
        assert!(snapshot.draft.is_none() && snapshot.original.is_none());
        // Only a parked draft is worth keeping; an in-flight session has none.
        assert_eq!(d.superseded_text(), None);
        // The superseded session can no longer write into the new one.
        assert!(d.edit(&old, "late".into()).is_err());
    }
    /// Releasing early is "I am done talking", never "throw it away".
    #[test]
    fn stop_before_the_microphone_is_live_is_deferred_not_refused_or_discarded() {
        for advance in 0..3 {
            let mut d = DictationCoordinator::new();
            let k = d.begin("early".into(), "p".into()).unwrap();
            if advance > 0 {
                d.loading(&k);
            }
            if advance > 1 {
                d.arming(&k);
            }
            let before = d.snapshot().phase;
            assert_eq!(d.request_stop(&k), Ok(StopRequest::Deferred));
            assert_eq!(d.snapshot().phase, before, "the session keeps starting");
            assert!(!d.take_deferred_stop(&k), "not before audio exists");
            d.loading(&k);
            d.arming(&k);
            assert!(d.recording(&k));
            assert!(d.take_deferred_stop(&k));
            assert!(!d.take_deferred_stop(&k), "honoured exactly once");
            assert_eq!(d.request_stop(&k), Ok(StopRequest::Now));
            assert_eq!(d.snapshot().phase, DictationPhase::Transcribing);
            assert_eq!(d.request_stop(&k), Ok(StopRequest::NotCapturing));
        }
    }
    #[test]
    fn deferred_stop_dies_with_its_session() {
        // Cancel, failure and a new session each forget an earlier early release,
        // so it can never stop a recording it was not meant for.
        let mut d = DictationCoordinator::new();
        let k = d.begin("a".into(), "p".into()).unwrap();
        d.request_stop(&k).unwrap();
        d.cancel(&k).unwrap();
        let k = d.begin("b".into(), "p".into()).unwrap();
        d.request_stop(&k).unwrap();
        assert!(d.fail(&k, fault("microphone", "unplugged")));
        let k = d.begin("c".into(), "p".into()).unwrap();
        d.loading(&k);
        d.arming(&k);
        d.recording(&k);
        assert!(!d.take_deferred_stop(&k));
        assert!(d
            .request_stop(&DictationKey {
                revision_id: 9,
                ..k
            })
            .is_err());
    }
    /// Only capture and transcription are "busy". A finished, failed or
    /// cancelled session must never hold maintenance (settings saves) hostage.
    #[test]
    fn only_capture_and_transcription_count_as_busy() {
        let mut d = DictationCoordinator::new();
        assert!(!d.is_busy());
        let k = d.begin("a".into(), "p".into()).unwrap();
        assert!(d.is_busy());
        d.cancel(&k).unwrap();
        assert!(!d.is_busy(), "cancelled");
        let k = d.begin("b".into(), "p".into()).unwrap();
        d.loading(&k);
        assert!(d.fail(&k, fault("model", "missing")));
        assert!(!d.is_busy(), "failed");
        let (mut d, k) = ready("words");
        assert!(!d.is_busy(), "ready");
        d.cancel(&k).unwrap();
        assert!(!d.is_busy());
        d.dismiss().unwrap();
        assert!(!d.is_busy());
    }
}
