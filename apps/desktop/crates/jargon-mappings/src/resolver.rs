use crate::*;
use caseless::Caseless;
use std::{collections::BTreeMap, ops::Range};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Utf8Range {
    pub start: usize,
    pub end: usize,
}
impl Utf8Range {
    pub(crate) fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
    pub(crate) fn valid(self, text: &str) -> bool {
        self.start < self.end
            && text.is_char_boundary(self.start)
            && text.is_char_boundary(self.end)
    }
}
impl From<Range<usize>> for Utf8Range {
    fn from(value: Range<usize>) -> Self {
        Self {
            start: value.start,
            end: value.end,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveOptions {
    pub use_mappings: bool,
    pub literal: bool,
    #[serde(default)]
    pub protected_ranges: Vec<Utf8Range>,
}
impl Default for ResolveOptions {
    fn default() -> Self {
        Self {
            use_mappings: true,
            literal: false,
            protected_ranges: vec![],
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrozenLibrary {
    pub(crate) schema_version: u32,
    pub(crate) epoch: u64,
    pub(crate) domain: Option<String>,
    pub(crate) normalization_version: String,
    pub(crate) versions: Vec<MappingVersion>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedMapping {
    pub version: VersionRef,
    pub alias: String,
    pub original_range: Utf8Range,
    pub mapped_range: Utf8Range,
    pub exact_body: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeaningEvidence {
    pub version: VersionRef,
    pub original_range: Utf8Range,
    pub definition: String,
    pub label: String,
    pub applicability: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingConflict {
    pub original_range: Utf8Range,
    pub candidates: Vec<VersionRef>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveResult {
    pub schema_version: u32,
    pub library_epoch: u64,
    pub normalization_version: String,
    pub original: String,
    pub mapped_text: String,
    pub applied: Vec<AppliedMapping>,
    pub meaning_evidence: Vec<MeaningEvidence>,
    pub conflicts: Vec<MappingConflict>,
    pub can_auto_insert: bool,
}
struct Normalized {
    text: String,
    boundaries: BTreeMap<usize, usize>,
}
fn normalized(input: &str, case_sensitive: bool) -> Normalized {
    let mut text = String::new();
    let mut boundaries = BTreeMap::new();
    boundaries.insert(0, 0);
    let mut last_whitespace = false;
    for (start, cluster) in input.grapheme_indices(true) {
        let end = start + cluster.len();
        if cluster.chars().all(char::is_whitespace) {
            if !last_whitespace {
                boundaries.insert(text.len(), start);
                text.push(' ');
            }
            boundaries.insert(text.len(), end);
            last_whitespace = true;
        } else {
            boundaries.insert(text.len(), start);
            let nfc = cluster.nfc().collect::<String>();
            if case_sensitive {
                text.push_str(&nfc);
            } else {
                text.extend(nfc.chars().default_case_fold().nfc());
            }
            boundaries.insert(text.len(), end);
            last_whitespace = false;
        }
    }
    Normalized { text, boundaries }
}
pub(crate) fn normalize_alias(input: &str, case_sensitive: bool) -> String {
    normalized(input, case_sensitive).text
}
pub(crate) fn aliases_collide(a: &Alias, b: &Alias) -> bool {
    let sensitive = a.case_sensitive && b.case_sensitive;
    normalize_alias(&a.text, sensitive) == normalize_alias(&b.text, sensitive)
}
fn token(c: char) -> bool {
    c.is_alphanumeric()
        || c == '_'
        || c == '\''
        || c == '’'
        || unicode_normalization::char::is_combining_mark(c)
}
fn whole_token(input: &str, range: Utf8Range) -> bool {
    !input[..range.start].chars().next_back().is_some_and(token)
        && !input[range.end..].chars().next().is_some_and(token)
}
/// Conservative lexical protection, supplemented by caller-provided literal spans.
/// Unclosed backticks protect through the end; URL/email tokens include all internal punctuation.
pub fn protected_ranges(input: &str) -> Vec<Utf8Range> {
    let mut ranges = vec![];
    let mut cursor = 0;
    while let Some(relative) = input[cursor..].find('`') {
        let start = cursor + relative;
        let width = input[start..].chars().take_while(|c| *c == '`').count();
        let delimiter = "`".repeat(width);
        let after = start + width;
        let end = input[after..]
            .find(&delimiter)
            .map_or(input.len(), |v| after + v + width);
        ranges.push(Utf8Range { start, end });
        cursor = end;
        if cursor == input.len() {
            break;
        }
    }
    let mut start = 0;
    for part in input.split_inclusive(char::is_whitespace) {
        let trimmed = part.trim_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | ',' | ';' | '!' | '?'
                )
        });
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("://")
            || lower.starts_with("www.")
            || (trimmed.contains('@')
                && trimmed.rsplit('@').next().is_some_and(|v| v.contains('.')))
        {
            let leading = part.find(trimmed).unwrap_or(0);
            if !trimmed.is_empty() {
                ranges.push(Utf8Range {
                    start: start + leading,
                    end: start + leading + trimmed.len(),
                });
            }
        }
        start += part.len();
    }
    ranges.sort_by_key(|r| (r.start, r.end));
    ranges.dedup();
    ranges
}
/// Account serialized UTF-8 bytes without allocating an intermediate JSON buffer.
/// Per-record overhead deliberately rounds up field names/container punctuation.
pub(crate) struct ResultBudget {
    pub(crate) used: usize,
}
struct CountingWriter {
    remaining: usize,
    written: usize,
}
impl std::io::Write for CountingWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(std::io::Error::other("mapping result budget"));
        }
        self.remaining -= bytes.len();
        self.written += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl ResultBudget {
    pub(crate) fn reserve(&mut self, value: &impl Serialize, overhead: usize) -> MappingResult<()> {
        let remaining = MAX_BUNDLE_BYTES
            .checked_sub(self.used)
            .and_then(|v| v.checked_sub(overhead))
            .ok_or_else(|| MappingError::Limit("Aggregate mapping result exceeds 16 MiB".into()))?;
        let mut writer = CountingWriter {
            remaining,
            written: 0,
        };
        serde_json::to_writer(&mut writer, value)
            .map_err(|_| MappingError::Limit("Aggregate mapping result exceeds 16 MiB".into()))?;
        self.used += writer.written + overhead;
        Ok(())
    }
    pub(crate) fn reference(&mut self, version: &MappingVersion) -> MappingResult<()> {
        self.reserve(
            &(
                &version.mapping_id,
                &version.version_id,
                version.revision,
                &version.digest,
            ),
            128,
        )
    }
    fn append(&mut self, target: &mut String, text: &str) -> MappingResult<()> {
        self.reserve(&text, 0)?;
        target.push_str(text);
        Ok(())
    }
}

struct Candidate<'a> {
    range: Utf8Range,
    version: &'a MappingVersion,
    alias: &'a Alias,
}
impl FrozenLibrary {
    pub fn versions(&self) -> &[MappingVersion] {
        &self.versions
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn resolve(
        &self,
        original: &str,
        options: &ResolveOptions,
    ) -> MappingResult<ResolveResult> {
        self.resolve_with_cancel(original, options, || false)
    }
    /// Cancellation returns no partial draft. The native coordinator still owns session/generation authority.
    pub fn resolve_with_cancel(
        &self,
        original: &str,
        options: &ResolveOptions,
        cancelled: impl Fn() -> bool,
    ) -> MappingResult<ResolveResult> {
        if original.len() > 64 * 1024 {
            return Err(MappingError::Limit(
                "Original exceeds 64 KiB resolver input limit".into(),
            ));
        }
        if options.protected_ranges.iter().any(|r| !r.valid(original)) {
            return Err(MappingError::Invalid(
                "Invalid UTF-8 protected range".into(),
            ));
        }
        if cancelled() {
            return Err(MappingError::Cancelled);
        }
        let mut result = ResolveResult {
            schema_version: SCHEMA_VERSION,
            library_epoch: self.epoch,
            normalization_version: self.normalization_version.clone(),
            original: original.into(),
            mapped_text: String::new(),
            applied: vec![],
            meaning_evidence: vec![],
            conflicts: vec![],
            can_auto_insert: true,
        };
        let mut budget = ResultBudget { used: 0 };
        budget.reserve(&result, 0)?;
        if !options.use_mappings || options.literal {
            budget.append(&mut result.mapped_text, original)?;
            return Ok(result);
        }
        let mut candidates =
            self.find_candidates(original, &options.protected_ranges, &cancelled)?;
        candidates.sort_by_key(|c| (c.range.start, std::cmp::Reverse(c.range.end)));
        let mut cursor = 0;
        let mut i = 0;
        while i < candidates.len() {
            if cancelled() {
                return Err(MappingError::Cancelled);
            }
            let range = candidates[i].range;
            if range.start < cursor {
                i += 1;
                continue;
            }
            budget.append(&mut result.mapped_text, &original[cursor..range.start])?;
            let mut j = i + 1;
            while j < candidates.len() && candidates[j].range == range {
                j += 1;
            }
            let mut same: Vec<&Candidate<'_>> = candidates[i..j].iter().collect();
            if same.iter().any(|c| c.version.draft.domain.is_some()) {
                same.retain(|c| c.version.draft.domain.is_some());
            }
            same.sort_by_key(|c| &c.version.version_id); // presentation ordering only; never picks a winner.
            same.dedup_by_key(|c| &c.version.version_id);
            apply_span(&mut result, &mut budget, original, range, &same)?;
            if result.mapped_text.len() > MAX_BUNDLE_BYTES {
                return Err(MappingError::Limit("Mapped result exceeds 16 MiB".into()));
            }
            cursor = range.end;
            i = j;
        }
        budget.append(&mut result.mapped_text, &original[cursor..])?;
        if result.mapped_text.len() > MAX_BUNDLE_BYTES {
            return Err(MappingError::Limit("Mapped result exceeds 16 MiB".into()));
        }
        Ok(result)
    }
    /// Every whole-token alias occurrence outside protected text, overlapping ones included.
    fn find_candidates<'a>(
        &'a self,
        original: &str,
        extra_protected: &[Utf8Range],
        cancelled: &impl Fn() -> bool,
    ) -> MappingResult<Vec<Candidate<'a>>> {
        let folded = normalized(original, false);
        let sensitive = normalized(original, true);
        let mut protected = protected_ranges(original);
        protected.extend(extra_protected);
        let mut candidates = vec![];
        for version in &self.versions {
            // Instruction activation is intentionally a separate explicit invocation path.
            if version.draft.kind == MappingKind::Instruction {
                continue;
            }
            for alias in &version.draft.aliases {
                if cancelled() {
                    return Err(MappingError::Cancelled);
                }
                let source = if alias.case_sensitive {
                    &sensitive
                } else {
                    &folded
                };
                let needle = normalize_alias(&alias.text, alias.case_sensitive);
                // Advance one code point after each hit, retaining overlapping occurrences.
                let mut search_from = 0;
                while let Some(relative) = source.text[search_from..].find(&needle) {
                    let start = search_from + relative;
                    let end = start + needle.len();
                    search_from = start
                        + source.text[start..]
                            .chars()
                            .next()
                            .ok_or(MappingError::Corrupt)?
                            .len_utf8();
                    if let (Some(&os), Some(&oe)) =
                        (source.boundaries.get(&start), source.boundaries.get(&end))
                    {
                        let range = Utf8Range { start: os, end: oe };
                        if whole_token(original, range)
                            && protected.iter().all(|p| {
                                !range.overlaps(*p)
                                    || (alias.allow_protected_whole_span && range == *p)
                            })
                        {
                            candidates.push(Candidate {
                                range,
                                version,
                                alias,
                            });
                            if candidates.len() > 100_000 {
                                return Err(MappingError::Limit(
                                    "Too many mapping candidates".into(),
                                ));
                            }
                        }
                    }
                }
            }
        }
        Ok(candidates)
    }
}
/// Writes one matched span: the original text plus a conflict when entries disagree, else the
/// phrase body or the original with its meaning evidence.
fn apply_span(
    result: &mut ResolveResult,
    budget: &mut ResultBudget,
    original: &str,
    range: Utf8Range,
    same: &[&Candidate<'_>],
) -> MappingResult<()> {
    if same.len() > 1 {
        budget.reserve(&range, 128)?;
        for candidate in same {
            budget.reference(candidate.version)?;
        }
        result.conflicts.push(MappingConflict {
            original_range: range,
            candidates: same.iter().map(|c| c.version.reference()).collect(),
        });
        budget.append(&mut result.mapped_text, &original[range.start..range.end])?;
        result.can_auto_insert = false;
    } else {
        let c = same[0];
        if c.version.draft.kind == MappingKind::Phrase {
            let start = result.mapped_text.len();
            budget.append(&mut result.mapped_text, &c.version.draft.body)?;
            budget.reference(c.version)?;
            budget.reserve(&(&c.alias.text, &range, &c.version.draft.body), 512)?;
            result.applied.push(AppliedMapping {
                version: c.version.reference(),
                alias: c.alias.text.clone(),
                original_range: range,
                mapped_range: Utf8Range {
                    start,
                    end: result.mapped_text.len(),
                },
                exact_body: c.version.draft.body.clone(),
            });
        } else {
            budget.append(&mut result.mapped_text, &original[range.start..range.end])?;
            budget.reference(c.version)?;
            budget.reserve(
                &(
                    &range,
                    &c.version.draft.body,
                    &c.version.draft.label,
                    &c.version.draft.applicability,
                ),
                512,
            )?;
            result.meaning_evidence.push(MeaningEvidence {
                version: c.version.reference(),
                original_range: range,
                definition: c.version.draft.body.clone(),
                label: c.version.draft.label.clone(),
                applicability: c.version.draft.applicability.clone(),
            });
        }
    }
    Ok(())
}
