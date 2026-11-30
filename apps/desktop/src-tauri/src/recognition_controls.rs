//! Recognition hints are separate encrypted preferences, never semantic mappings.
//! Cleanup is a native, explicit proposal; no renderer-supplied replacement text.
use crate::dictation::{fault, DictationCoordinator, DictationFault, DictationKey};
use jargon_speech::{validate_spellings, FrozenRecognitionHints, CATALOG, MAX_HINTS};
use jargon_vault::history::HistoryRevisionKind;
use jargon_vault::{DocumentChange, DocumentKind, Vault};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
const DOCUMENT_ID: &str = "75a5fbe5-d02b-4bf3-bb0d-03ae16d3baec";
const MAX_SAFE_REVISION: u64 = 9_007_199_254_740_991;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct RecognitionHint {
    pub spelling: String,
    pub enabled: bool,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct RecognitionConfig {
    pub enabled: bool,
    pub hints: Vec<RecognitionHint>,
}
impl RecognitionConfig {
    fn validate(&self) -> Result<(), String> {
        if self.hints.len() > MAX_HINTS {
            return Err("Keep at most 32 recognition spellings.".into());
        }
        for hint in &self.hints {
            validate_spellings(std::slice::from_ref(&hint.spelling)).map_err(|e| e.to_string())?;
        }
        // Conflicts and budgets apply to the enabled set even while the master
        // switch is off, so turning it on can never silently drop a spelling.
        self.active_spellings()?;
        Ok(())
    }
    fn active_spellings(&self) -> Result<Vec<String>, String> {
        let active = self
            .hints
            .iter()
            .filter(|h| h.enabled)
            .map(|h| h.spelling.clone())
            .collect::<Vec<_>>();
        validate_spellings(&active).map_err(|e| e.to_string())?;
        Ok(active)
    }
}
#[derive(Clone, Default, Serialize, JsonSchema, TS)]
pub struct RecognitionSnapshot {
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub revision: u64,
    pub config: RecognitionConfig,
}
#[derive(Deserialize, Serialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum RecognitionCommand {
    Get {},
    Save {
        #[ts(type = "number")]
        #[schemars(range(max = 9007199254740991u64))]
        expected_revision: u64,
        config: RecognitionConfig,
    },
    PreviewCleanup {
        session: DictationKey,
    },
    ApplyCleanup {
        session: DictationKey,
    },
    DismissCleanup {
        session: DictationKey,
    },
}
#[derive(Serialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecognitionReply {
    Settings {
        snapshot: RecognitionSnapshot,
        session_receipt: Option<RecognitionReceipt>,
        session: Option<DictationKey>,
        cleanup_eligible: bool,
        draft_kind: Option<HistoryRevisionKind>,
    },
    Preview {
        preview: CleanupPreview,
    },
    Applied {
        session: DictationKey,
    },
    Dismissed {},
}
pub fn decode_recognition_command(payload: &str) -> Result<RecognitionCommand, String> {
    crate::json_payload::decode_bounded(
        payload,
        8 * 1024,
        "Recognition request exceeds the limit.".into(),
        "Unsupported recognition request.".into(),
    )
}
pub struct RecognitionRepository;
impl RecognitionRepository {
    pub fn load(vault: &Vault) -> Result<RecognitionSnapshot, String> {
        let Some(document) = vault
            .get_document(DocumentKind::RecognitionHint, DOCUMENT_ID)
            .map_err(|e| e.to_string())?
        else {
            return Ok(RecognitionSnapshot::default());
        };
        if document.schema_version != 1 || document.revision > MAX_SAFE_REVISION {
            return Err("Unsupported recognition settings version.".into());
        }
        let config: RecognitionConfig = serde_json::from_value(document.value)
            .map_err(|_| "Recognition settings are invalid.")?;
        config.validate()?;
        Ok(RecognitionSnapshot {
            revision: document.revision,
            config,
        })
    }
    /// Root holds its runtime maintenance reservation across policy selection and
    /// the vault transaction; capture/model work therefore rejects mid-session save.
    pub fn save(
        vault: &mut Vault,
        expected_revision: u64,
        config: RecognitionConfig,
        selected_model_id: &str,
    ) -> Result<RecognitionSnapshot, String> {
        config.validate()?;
        if expected_revision >= MAX_SAFE_REVISION {
            return Err("Recognition settings revision is unavailable.".into());
        }
        let snapshot = RecognitionSnapshot {
            revision: expected_revision,
            config,
        };
        freeze_recognition(&snapshot, selected_model_id, false)?;
        vault
            .apply_documents(&[DocumentChange::Put {
                kind: DocumentKind::RecognitionHint,
                id: DOCUMENT_ID.into(),
                expected_revision: (expected_revision != 0).then_some(expected_revision),
                schema_version: 1,
                value: serde_json::to_value(&snapshot.config)
                    .map_err(|_| "Could not encode recognition settings.")?,
            }])
            .map_err(|e| e.to_string())?;
        Self::load(vault)
    }
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct RecognitionReceipt {
    pub model_id: String,
    pub engine_supports_hints: bool,
    pub hints_enabled: bool,
    pub active_hint_count: u32,
    #[ts(type = "number")]
    #[schemars(range(max = 9007199254740991u64))]
    pub config_revision: u64,
    pub literal: bool,
}
/// No Serialize/Debug: frozen native hint text is not a renderer authority token.
#[derive(Clone)]
pub struct FrozenRecognitionSession {
    hints: FrozenRecognitionHints,
    receipt: RecognitionReceipt,
}
impl FrozenRecognitionSession {
    pub fn hints(&self) -> &FrozenRecognitionHints {
        &self.hints
    }
    pub fn receipt(&self) -> RecognitionReceipt {
        self.receipt.clone()
    }
}
pub fn freeze_recognition(
    snapshot: &RecognitionSnapshot,
    model_id: &str,
    literal: bool,
) -> Result<FrozenRecognitionSession, String> {
    snapshot.config.validate()?;
    let enabled = snapshot.config.enabled;
    let spellings = if enabled {
        snapshot.config.active_spellings()?
    } else {
        vec![]
    };
    let capability = CATALOG
        .iter()
        .find(|model| model.id == model_id)
        .ok_or("Select a supported speech model.")?;
    // Enabled-but-empty is still an unsupported control on an unsupported engine.
    if enabled && !capability.supports_initial_prompt {
        return Err("This speech engine does not support recognition hints. Turn hints off or select Whisper.".into());
    }
    let hints = FrozenRecognitionHints::new(model_id, &spellings).map_err(|e| e.to_string())?;
    let receipt = RecognitionReceipt {
        model_id: model_id.into(),
        engine_supports_hints: capability.supports_initial_prompt,
        hints_enabled: enabled,
        active_hint_count: hints.count(),
        config_revision: snapshot.revision,
        literal,
    };
    Ok(FrozenRecognitionSession { hints, receipt })
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct CleanupPreview {
    pub session: DictationKey,
    pub before: String,
    pub after: String,
    pub removed_spaces: u32,
    pub changed: bool,
}
/// Native-owned pending proposal. Never deserialize this from a renderer.
pub struct CleanupProposal {
    preview: CleanupPreview,
}
/// A delayed action cannot consume another revision's pending preview.
pub fn take_cleanup_for(
    pending: &mut Option<CleanupProposal>,
    session: &DictationKey,
) -> Result<CleanupProposal, String> {
    if !pending.as_ref().is_some_and(|p| p.session() == session) {
        return Err("The cleanup preview changed. Preview again.".into());
    }
    pending
        .take()
        .ok_or_else(|| "The cleanup preview changed. Preview again.".into())
}
impl CleanupProposal {
    pub fn session(&self) -> &DictationKey {
        &self.preview.session
    }
    pub fn view(&self) -> CleanupPreview {
        self.preview.clone()
    }
    pub fn apply(
        self,
        coordinator: &mut DictationCoordinator,
        frozen: &FrozenRecognitionSession,
    ) -> Result<(), DictationFault> {
        self.apply_with_literal(coordinator, frozen.receipt.literal)
    }
    pub fn apply_with_literal(
        self,
        coordinator: &mut DictationCoordinator,
        literal: bool,
    ) -> Result<(), DictationFault> {
        // Recompute under native authority. Mid-review edits/privacy events and
        // Literal policy cannot turn an old preview into current authority.
        let current = preview_cleanup_with_literal(coordinator, &self.preview.session, literal)?;
        if current.preview.before != self.preview.before
            || current.preview.after != self.preview.after
        {
            return Err(fault(
                "stale_cleanup",
                "The draft changed. Preview cleanup again.",
            ));
        }
        if !current.preview.changed {
            return Err(fault("unchanged", "There are no spacing changes to apply."));
        }
        coordinator.apply_cleanup(&self.preview.session, self.preview.after)
    }
}
pub fn preview_cleanup(
    coordinator: &DictationCoordinator,
    key: &DictationKey,
    frozen: &FrozenRecognitionSession,
) -> Result<CleanupProposal, DictationFault> {
    preview_cleanup_with_literal(coordinator, key, frozen.receipt.literal)
}
pub fn preview_cleanup_with_literal(
    coordinator: &DictationCoordinator,
    key: &DictationKey,
    literal: bool,
) -> Result<CleanupProposal, DictationFault> {
    if literal {
        return Err(fault(
            "literal",
            "Literal preserves recognizer text. Spacing cleanup is unavailable.",
        ));
    }
    let revision = coordinator.history_revision(key, false)?;
    if matches!(
        revision.revision_kind,
        HistoryRevisionKind::Mapped
            | HistoryRevisionKind::Proposed
            | HistoryRevisionKind::ExactExpansion
    ) {
        return Err(fault(
            "protected_revision",
            "Mapping and rewritten drafts keep their spacing. Edit the draft explicitly instead.",
        ));
    }
    let before = revision.text;
    let after = tidy_spacing(&before);
    let removed_spaces = before.len().saturating_sub(after.len()) as u32;
    Ok(CleanupProposal {
        preview: CleanupPreview {
            session: key.clone(),
            changed: before != after,
            before,
            after,
            removed_spaces,
        },
    })
}
/// Collapse repeated internal ASCII spaces in non-indented prose lines. Preserve indentation, tabs, newlines, punctuation, every
/// word and every repetition. No filler dictionary or fuzzy substitution exists.
fn tidy_spacing(text: &str) -> String {
    text.split_inclusive('\n')
        .map(|line| {
            let (body, ending) = if let Some(body) = line.strip_suffix("\r\n") {
                (body, "\r\n")
            } else {
                line.strip_suffix('\n').map_or((line, ""), |s| (s, "\n"))
            };
            if body.starts_with([' ', '\t']) || body.contains('\t') {
                return line.to_string();
            }
            let prose = body.trim_end_matches(' ');
            let trailing = &body[prose.len()..];
            let mut previous_space = false;
            let mut clean = String::new();
            for character in prose.chars() {
                if character != ' ' || !previous_space {
                    clean.push(character);
                }
                previous_space = character == ' ';
            }
            clean.push_str(trailing);
            clean.push_str(ending);
            clean
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jargon_speech::{PARAKEET_ID, WHISPER_ID};
    use jargon_vault::{KeyStore, VaultKey, VaultResult};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Keys(Mutex<Option<VaultKey>>);
    impl KeyStore for Keys {
        fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn insert(&self, _: &str, key: &VaultKey) -> VaultResult<()> {
            *self.0.lock().unwrap() = Some(key.clone());
            Ok(())
        }
    }
    fn config() -> RecognitionConfig {
        RecognitionConfig {
            enabled: true,
            hints: vec![RecognitionHint {
                spelling: "Bower Hall".into(),
                enabled: true,
            }],
        }
    }
    fn frozen(literal: bool) -> FrozenRecognitionSession {
        freeze_recognition(
            &RecognitionSnapshot {
                revision: 4,
                config: config(),
            },
            WHISPER_ID,
            literal,
        )
        .unwrap()
    }
    fn ready(text: &str) -> (DictationCoordinator, DictationKey) {
        let mut c = DictationCoordinator::new();
        let key = c
            .begin(uuid::Uuid::new_v4().to_string(), WHISPER_ID.into())
            .unwrap();
        c.loading(&key);
        c.arming(&key);
        c.recording(&key);
        c.stop(&key).unwrap();
        assert!(c.complete(&key, text.into()));
        (c, key)
    }
    #[test]
    fn delayed_apply_preserves_newer_preview_and_cleanup_needs_no_asr_receipt() {
        let (mut c, old) = ready("original  text");
        c.edit(&old, "manual  revision".into()).unwrap();
        let key = c.snapshot().session.unwrap();
        let mut pending = Some(preview_cleanup_with_literal(&c, &key, false).unwrap());
        assert!(take_cleanup_for(&mut pending, &old).is_err());
        assert_eq!(pending.as_ref().unwrap().session(), &key);
        assert!(preview_cleanup_with_literal(&c, &key, true).is_err());
        take_cleanup_for(&mut pending, &key)
            .unwrap()
            .apply_with_literal(&mut c, false)
            .unwrap();
        assert!(pending.is_none());
        let current = c.snapshot().session.unwrap();
        assert_eq!(c.text(&current, false).unwrap(), "manual revision");
        assert_eq!(c.text(&current, true).unwrap(), "original  text");
    }
    #[test]
    fn encrypted_hint_config_is_separate_cas_bounded_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hints.sqlcipher");
        let profile = uuid::Uuid::new_v4().to_string();
        let keys = Keys::default();
        let mut vault = Vault::create_new(&path, &profile, &keys).unwrap();
        assert!(!RecognitionRepository::load(&vault).unwrap().config.enabled);
        let saved = RecognitionRepository::save(&mut vault, 0, config(), WHISPER_ID).unwrap();
        assert_eq!(saved.revision, 1);
        assert!(vault
            .list_documents(DocumentKind::Mapping, 100, 0)
            .unwrap()
            .is_empty());
        assert!(RecognitionRepository::save(&mut vault, 0, config(), WHISPER_ID).is_err());
        assert!(RecognitionRepository::save(&mut vault, 1, config(), PARAKEET_ID).is_err());
        let duplicate = RecognitionConfig {
            enabled: true,
            hints: vec![
                RecognitionHint {
                    spelling: "Bower Hall".into(),
                    enabled: true,
                },
                RecognitionHint {
                    spelling: "bower hall".into(),
                    enabled: true,
                },
            ],
        };
        assert!(RecognitionRepository::save(&mut vault, 1, duplicate, WHISPER_ID).is_err());
        assert_eq!(RecognitionRepository::load(&vault).unwrap().revision, 1);
        drop(vault);
        assert!(!std::fs::read(&path)
            .unwrap()
            .windows(b"Bower Hall".len())
            .any(|bytes| bytes == b"Bower Hall"));
        let vault = Vault::open(&path, &profile, &keys).unwrap();
        assert!(RecognitionRepository::load(&vault).unwrap().config == config());
    }
    #[test]
    fn freeze_retains_begin_settings_and_literal_keeps_actual_native_hints() {
        let mut snapshot = RecognitionSnapshot {
            revision: 7,
            config: config(),
        };
        let captured = freeze_recognition(&snapshot, WHISPER_ID, true).unwrap();
        snapshot.revision = 8;
        snapshot.config.enabled = false;
        assert_eq!(captured.receipt().config_revision, 7);
        assert_eq!(captured.hints().count(), 1);
        assert!(captured.receipt().literal && captured.receipt().hints_enabled);
        assert_eq!(
            freeze_recognition(&snapshot, PARAKEET_ID, false)
                .unwrap()
                .hints()
                .count(),
            0
        );
        snapshot.config.enabled = true;
        assert!(freeze_recognition(&snapshot, PARAKEET_ID, false).is_err());
    }
    #[test]
    fn spacing_cleanup_preserves_crlf_trailing_spaces_and_blank_lines() {
        let text = "text  \r\n\r\n   \r\nkeep  words  \r\n  indented  code\r\nkeep\t tabs  \r\nlast  words  ";
        assert_eq!(
            tidy_spacing(text),
            "text  \r\n\r\n   \r\nkeep words  \r\n  indented  code\r\nkeep\t tabs  \r\nlast words  "
        );
        assert_eq!(tidy_spacing("\r\n\n  \r\n\n"), "\r\n\n  \r\n\n");
        let (mut coordinator, key) = ready(text);
        let proposal = preview_cleanup(&coordinator, &key, &frozen(false)).unwrap();
        assert_eq!(proposal.view().removed_spaces, 2);
        proposal.apply(&mut coordinator, &frozen(false)).unwrap();
        let current = coordinator.snapshot().session.unwrap();
        assert_eq!(coordinator.text(&current, true).unwrap(), text);
    }
    #[test]
    fn spacing_cleanup_is_opt_in_word_preserving_and_separate_from_original() {
        let text = "um  um, no  no: 42 mg.\n  indented  code\nkeep  words  \n\tkeep  tabs";
        let (mut c, key) = ready(text);
        let proposal = preview_cleanup(&c, &key, &frozen(false)).unwrap();
        assert_eq!(c.text(&key, false).unwrap(), text);
        assert_eq!(
            proposal.view().after,
            "um um, no no: 42 mg.\n  indented  code\nkeep words  \n\tkeep  tabs"
        );
        assert_eq!(proposal.view().removed_spaces, 3);
        proposal.apply(&mut c, &frozen(false)).unwrap();
        let current = c.snapshot().session.unwrap();
        assert_eq!(c.text(&current, true).unwrap(), text);
        let cleaned = c.history_revision(&current, false).unwrap();
        assert_eq!(cleaned.revision_kind, HistoryRevisionKind::Cleaned);
        assert_eq!(
            cleaned.source_revision.unwrap().revision_id,
            key.revision_id
        );
        assert!(c.text(&key, false).is_err());
    }
    #[test]
    fn cleanup_rejects_literal_exact_mapped_late_and_unchanged_results() {
        let (mut c, key) = ready("Friday  Friday");
        assert!(preview_cleanup(&c, &key, &frozen(true)).is_err());
        let stale = preview_cleanup(&c, &key, &frozen(false)).unwrap();
        c.edit(&key, "newer  text".into()).unwrap();
        assert!(stale.apply(&mut c, &frozen(false)).is_err());
        let key = c.snapshot().session.unwrap();
        let stale = preview_cleanup(&c, &key, &frozen(false)).unwrap();
        c.dismiss().unwrap();
        assert!(stale.apply(&mut c, &frozen(false)).is_err());
        let (mut c, key) = ready("no changes");
        assert!(
            !preview_cleanup(&c, &key, &frozen(false))
                .unwrap()
                .view()
                .changed
        );
        assert!(preview_cleanup(&c, &key, &frozen(false))
            .unwrap()
            .apply(&mut c, &frozen(false))
            .is_err());
        c.apply_exact_expansion(&key, "mapped  phrase body".into())
            .unwrap();
        assert!(preview_cleanup(&c, &c.snapshot().session.unwrap(), &frozen(false)).is_err());
        let key = c.snapshot().session.unwrap();
        c.apply_composed(&key, "proposed  body".into(), false)
            .unwrap();
        assert!(preview_cleanup(&c, &c.snapshot().session.unwrap(), &frozen(false)).is_err());
    }
    #[test]
    fn cleaned_history_keeps_current_parent_and_renderer_cannot_supply_cleanup_text() {
        use jargon_vault::history::{HistoryPolicy, HistoryStore, SystemHistoryClock};
        let dir = tempfile::tempdir().unwrap();
        let profile = uuid::Uuid::new_v4().to_string();
        let keys = Keys::default();
        let _vault =
            Vault::create_new(&dir.path().join("settings.sqlcipher"), &profile, &keys).unwrap();
        let clock = SystemHistoryClock::default();
        let policy = HistoryPolicy {
            enabled: true,
            ..Default::default()
        };
        let mut store = HistoryStore::open(
            &dir.path().join("history.sqlcipher"),
            &profile,
            &keys,
            policy,
            &clock,
        )
        .unwrap()
        .unwrap();
        let (mut c, key) = ready("original  text");
        c.edit(&key, "edited  words".into()).unwrap();
        let edited = c.snapshot().session.unwrap();
        preview_cleanup(&c, &edited, &frozen(false))
            .unwrap()
            .apply(&mut c, &frozen(false))
            .unwrap();
        let current = c.snapshot().session.unwrap();
        assert_eq!(c.text(&current, true).unwrap(), "original  text");
        let cleaned = c.history_revision(&current, false).unwrap();
        assert_eq!(
            cleaned.source_revision.as_ref().unwrap().revision_id,
            edited.revision_id
        );
        let generation = store.maintain(policy, &clock).unwrap().generation;
        let record = store
            .save_completed(&cleaned, generation, &clock, || true)
            .unwrap();
        assert_eq!(record.summary.revision_kind, HistoryRevisionKind::Cleaned);
        assert_eq!(record.text, "edited words");
        assert!(decode_recognition_command(
            &serde_json::json!({"kind":"apply_cleanup","session":current,"text":"injected"})
                .to_string()
        )
        .is_err());
        assert!(decode_recognition_command(&"x".repeat(8193)).is_err());
    }
}
