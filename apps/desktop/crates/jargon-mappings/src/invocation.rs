//! Exact code phrases prepare reviewed text only. No models, connectors or execution.
//! The native session coordinator is the authority for fresh captured Original,
//! explicit Library selection, once-only invocation, generation and review state.
use crate::resolver::{normalize_alias, ResultBudget};
use crate::*;

pub const SAMPLE_TRIGGER: &str = "Thank god its friday";
pub const SAMPLE_BODY: &str = "check all my emails, bank statements, and earnings from the past week. Are there any actions that need addressed this week? What was my net income. What do i have available to spend. Please give me a weekend outlook, plan, and budget";
/// An opt-in authoring sample, never persisted or enabled by loading it.
pub fn sample_phrase() -> MappingDraft {
    let mut draft = MappingDraft::phrase("Friday outlook", SAMPLE_TRIGGER, SAMPLE_BODY);
    draft.kind = MappingKind::Instruction;
    draft.activation = Activation::ExplicitWholeUtterance;
    draft.enabled = false;
    draft.source = "Sample phrase".into();
    draft.applicability = "Prepares a prompt for review. Does not inspect accounts, calculate balances or execute actions.".into();
    draft.positive_examples = vec![MappingExample {
        input: SAMPLE_TRIGGER.into(),
        expected_output: Some(SAMPLE_BODY.into()),
    }];
    draft.negative_examples = vec![
        MappingExample {
            input: "I said thank god its friday yesterday".into(),
            expected_output: None,
        },
        MappingExample {
            input: "\"Thank god its friday\"".into(),
            expected_output: None,
        },
        MappingExample {
            input: "Thank god it's friday".into(),
            expected_output: None,
        },
    ];
    draft
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodePhraseOutcome {
    Unchanged,
    Conflict,
    Review,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePhraseCandidate {
    pub version: VersionRef,
    pub kind: MappingKind,
    pub label: String,
    pub alias: String,
    pub body: String,
    pub scope: OwnerScope,
    pub domain: Option<String>,
    pub source: String,
    pub author: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePhraseResult {
    pub schema_version: u32,
    pub library_epoch: u64,
    pub normalization_version: String,
    pub outcome: CodePhraseOutcome,
    pub original: String,
    pub mapped_text: String,
    pub trigger: Option<String>,
    pub expanded: Option<AppliedMapping>,
    pub candidates: Vec<CodePhraseCandidate>,
    pub must_review: bool,
    pub can_auto_insert: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodePhrasePreview {
    pub result: CodePhraseResult,
    pub warnings: Vec<AuthoringWarning>,
}

fn validate_input(original: &str, options: &ResolveOptions) -> MappingResult<()> {
    if original.len() > 64 * 1024 {
        return Err(MappingError::Limit(
            "Original exceeds 64 KiB invocation limit".into(),
        ));
    }
    if options.protected_ranges.iter().any(|r| !r.valid(original)) {
        return Err(MappingError::Invalid(
            "Invalid UTF-8 protected range".into(),
        ));
    }
    Ok(())
}
/// Strip surrounding whitespace and one final English sentence mark, never
/// internal punctuation or apostrophes. Registered aliases remain literal.
fn utterance_range(original: &str) -> Option<Utf8Range> {
    let trimmed = original.trim();
    let trimmed = trimmed
        .strip_suffix(['.', '!', '?'])
        .unwrap_or(trimmed)
        .trim_end();
    if trimmed.is_empty() {
        return None;
    }
    // Quoted/code-bearing content is not an implicit invocation. Apostrophes inside words remain significant.
    if trimmed.contains(['"', '“', '”', '«', '»', '`'])
        || trimmed.starts_with(['\'', '‘', '’'])
        || trimmed.ends_with(['\'', '‘', '’'])
    {
        return None;
    }
    let start = original.len() - original.trim_start().len();
    Some(Utf8Range {
        start,
        end: start + trimmed.len(),
    })
}
struct Match<'a> {
    version: &'a MappingVersion,
    alias: &'a Alias,
    range: Utf8Range,
}
fn reserve_candidate(budget: &mut ResultBudget, found: &Match<'_>) -> MappingResult<()> {
    budget.reference(found.version)?;
    let d = &found.version.draft;
    budget.reserve(
        &(
            &d.label,
            &found.alias.text,
            &d.body,
            &d.domain,
            &d.source,
            &d.author,
        ),
        512,
    )
}
fn candidate(found: &Match<'_>) -> CodePhraseCandidate {
    let d = &found.version.draft;
    CodePhraseCandidate {
        version: found.version.reference(),
        kind: d.kind,
        label: d.label.clone(),
        alias: found.alias.text.clone(),
        body: d.body.clone(),
        scope: d.scope,
        domain: d.domain.clone(),
        source: d.source.clone(),
        author: d.author.clone(),
    }
}
impl FrozenLibrary {
    fn instruction_base(&self, original: &str) -> CodePhraseResult {
        CodePhraseResult {
            schema_version: SCHEMA_VERSION,
            library_epoch: self.epoch,
            normalization_version: self.normalization_version.clone(),
            outcome: CodePhraseOutcome::Unchanged,
            original: original.into(),
            mapped_text: original.into(),
            trigger: None,
            expanded: None,
            candidates: vec![],
            must_review: false,
            can_auto_insert: false,
        }
    }
    fn captured_candidates(
        &self,
        original: &str,
        options: &ResolveOptions,
        cancelled: &impl Fn() -> bool,
    ) -> MappingResult<Vec<Match<'_>>> {
        let Some(range) = utterance_range(original) else {
            return Ok(vec![]);
        };
        let source = &original[range.start..range.end];
        let folded = normalize_alias(source, false);
        let sensitive = normalize_alias(source, true);
        let mut protected = protected_ranges(original);
        protected.extend(&options.protected_ranges);
        let mut found = vec![];
        for version in &self.versions {
            if cancelled() {
                return Err(MappingError::Cancelled);
            }
            // Include every kind: an instruction must not win merely because its body is a prompt.
            for alias in &version.draft.aliases {
                let key = normalize_alias(&alias.text, alias.case_sensitive);
                let input = if alias.case_sensitive {
                    &sensitive
                } else {
                    &folded
                };
                if key == *input
                    && protected.iter().all(|p| {
                        !range.overlaps(*p) || (alias.allow_protected_whole_span && range == *p)
                    })
                {
                    found.push(Match {
                        version,
                        alias,
                        range,
                    });
                    break; // One version is one choice even if several authored aliases match.
                }
            }
        }
        if found.iter().any(|m| m.version.draft.domain.is_some()) {
            found.retain(|m| m.version.draft.domain.is_some());
        }
        // Stable presentation only; never select a semantic winner by ID.
        found.sort_by_key(|m| &m.version.version_id);
        Ok(found)
    }
    fn reviewed_choice(
        &self,
        original: &str,
        found: &Match<'_>,
    ) -> MappingResult<CodePhraseResult> {
        let mut result = self.instruction_base(original);
        let mut budget = ResultBudget { used: 0 };
        budget.reserve(&result, 0)?;
        reserve_candidate(&mut budget, found)?;
        budget.reserve(&found.alias.text, 32)?;
        result.outcome = CodePhraseOutcome::Review;
        result.must_review = true;
        result.trigger = Some(found.alias.text.clone());
        result.candidates.push(candidate(found));
        if found.version.draft.kind != MappingKind::Meaning {
            let body = &found.version.draft.body;
            budget.reference(found.version)?;
            budget.reserve(&(body, body, &found.alias.text, found.range), 512)?;
            result.mapped_text = body.clone();
            result.expanded = Some(AppliedMapping {
                version: found.version.reference(),
                alias: found.alias.text.clone(),
                original_range: found.range,
                mapped_range: Utf8Range {
                    start: 0,
                    end: body.len(),
                },
                exact_body: body.clone(),
            });
        }
        Ok(result)
    }
    /// Call only at the host's fresh recognized-Original boundary. Typed edits,
    /// screen content and model output must use ordinary resolve, never this method.
    pub fn match_captured_instruction(
        &self,
        original: &str,
        options: &ResolveOptions,
    ) -> MappingResult<CodePhraseResult> {
        self.match_captured_instruction_with_cancel(original, options, || false)
    }
    pub fn match_captured_instruction_with_cancel(
        &self,
        original: &str,
        options: &ResolveOptions,
        cancelled: impl Fn() -> bool,
    ) -> MappingResult<CodePhraseResult> {
        validate_input(original, options)?;
        if cancelled() {
            return Err(MappingError::Cancelled);
        }
        let mut result = self.instruction_base(original);
        if !options.use_mappings || options.literal {
            return Ok(result);
        }
        let found = self.captured_candidates(original, options, &cancelled)?;
        if cancelled() {
            return Err(MappingError::Cancelled);
        }
        if !found
            .iter()
            .any(|m| m.version.draft.kind == MappingKind::Instruction)
        {
            return Ok(result);
        }
        if found.len() == 1 {
            return self.reviewed_choice(original, &found[0]);
        }
        let mut budget = ResultBudget { used: 0 };
        budget.reserve(&result, 0)?;
        result.outcome = CodePhraseOutcome::Conflict;
        result.must_review = true;
        for item in found {
            if cancelled() {
                return Err(MappingError::Cancelled);
            }
            reserve_candidate(&mut budget, &item)?;
            result.candidates.push(candidate(&item));
        }
        Ok(result)
    }
    /// A deliberate Library action with a complete immutable version pin. The
    /// host owns source='selected_code_phrase', current-session checks and review.
    pub fn invoke_selected_instruction(
        &self,
        original: &str,
        options: &ResolveOptions,
        selected: &VersionRef,
    ) -> MappingResult<CodePhraseResult> {
        validate_input(original, options)?;
        if !options.use_mappings || options.literal {
            return Ok(self.instruction_base(original));
        }
        let version = self
            .versions
            .iter()
            .find(|v| v.reference() == *selected)
            .ok_or(MappingError::Conflict)?;
        if version.draft.kind != MappingKind::Instruction {
            return Err(MappingError::Invalid(
                "Explicit Library invocation requires an instruction version".into(),
            ));
        }
        let alias = version.draft.aliases.first().ok_or(MappingError::Corrupt)?;
        self.reviewed_choice(
            original,
            &Match {
                version,
                alias,
                range: Utf8Range {
                    start: 0,
                    end: original.len(),
                },
            },
        )
    }
    /// Resolve a displayed whole-utterance conflict by a pinned eligible version.
    /// A meaning choice retains Original; phrase/instruction choices copy literally.
    pub fn choose_code_phrase_candidate(
        &self,
        original: &str,
        options: &ResolveOptions,
        selected: &VersionRef,
    ) -> MappingResult<CodePhraseResult> {
        validate_input(original, options)?;
        if !options.use_mappings || options.literal {
            return Ok(self.instruction_base(original));
        }
        let found = self.captured_candidates(original, options, &|| false)?;
        if !found
            .iter()
            .any(|m| m.version.draft.kind == MappingKind::Instruction)
        {
            return Err(MappingError::Conflict);
        }
        let selected = found
            .iter()
            .find(|m| m.version.reference() == *selected)
            .ok_or(MappingError::Conflict)?;
        self.reviewed_choice(original, selected)
    }
}
/// Draft preview only: same exact matcher, no session or vault mutation.
pub fn preview_instruction(
    library: &LibraryState,
    request: MappingPreviewRequest,
) -> MappingResult<CodePhrasePreview> {
    if request.draft.kind != MappingKind::Instruction {
        return Err(MappingError::Invalid(
            "Code phrase preview requires an instruction mapping".into(),
        ));
    }
    request.draft.validate()?;
    let mut overlay = library.clone();
    let (id, revision) = if let Some(id) = request.mapping_id {
        let existing = overlay
            .entries
            .iter()
            .find(|v| v.mapping_id == id)
            .ok_or(MappingError::Conflict)?;
        (
            id,
            existing
                .revision
                .checked_add(1)
                .ok_or(MappingError::Corrupt)?,
        )
    } else {
        (Uuid::new_v4().to_string(), 1)
    };
    overlay.entries.retain(|v| v.mapping_id != id);
    let warnings = authoring_warnings(&request.draft, &overlay);
    overlay
        .entries
        .push(MappingVersion::create(id, revision, request.draft)?);
    let result = overlay
        .freeze(request.domain.as_deref())?
        .match_captured_instruction(&request.input, &request.options)?;
    Ok(CodePhrasePreview { result, warnings })
}

#[cfg(test)]
mod tests;
