//! Deterministic cue layer: match the user's plain words to specific terms of
//! art and name only the matched terms in the Prompt-intent system text. The
//! data lives in `vocabulary/<pack>.json`; its format is in that folder's
//! README. A request that matches no cue compiles exactly as before.

use std::sync::OnceLock;

use serde::Deserialize;

use crate::lexicon::{word_matches, words, Pack};
use crate::Perspective;

/// Most cues named in the full system text.
pub const MAX_CUES: usize = 6;
/// Most cues named in the compact system text.
pub const MAX_CUES_COMPACT: usize = 4;

// The user's own words stay and the term goes beside them: told only to "name"
// each term, the bundled model swapped the user's description for the term and
// dropped details the user gave.
const HEADER_FULL: &str = "Terms for this request: the user described these. Keep the user's own words for each and add its term beside them in parentheses; never replace their words or drop their details, and add nothing the term implies beyond what they said:";
const HEADER_COMPACT: &str =
    "Terms to use (keep the user's words, add each term beside them in parentheses, add nothing):";

/// One cue: plain-word triggers for a term of art.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub term: String,
    pub means: String,
    pub when: Vec<String>,
    #[serde(default)]
    pub unless: Vec<String>,
    pub examples: Vec<String>,
    pub non_examples: Vec<String>,
    /// Plain-language requests for this term that the triggers need not
    /// match; meaning matching compares requests with them.
    #[serde(default)]
    pub plain: Vec<String>,
}

/// The bundled files, in pack order.
pub(crate) const FILES: [(Pack, &str, &str); 14] = [
    (
        Pack::Interface,
        "interface",
        include_str!("../vocabulary/interface.json"),
    ),
    (
        Pack::Motion,
        "motion",
        include_str!("../vocabulary/motion.json"),
    ),
    (
        Pack::Software,
        "software",
        include_str!("../vocabulary/software.json"),
    ),
    (
        Pack::Product,
        "product",
        include_str!("../vocabulary/product.json"),
    ),
    (
        Pack::Marketing,
        "marketing",
        include_str!("../vocabulary/marketing.json"),
    ),
    (
        Pack::Writing,
        "writing",
        include_str!("../vocabulary/writing.json"),
    ),
    (Pack::Game, "game", include_str!("../vocabulary/game.json")),
    (
        Pack::Systems,
        "systems",
        include_str!("../vocabulary/systems.json"),
    ),
    (
        Pack::Agents,
        "agents",
        include_str!("../vocabulary/agents.json"),
    ),
    (
        Pack::Social,
        "social",
        include_str!("../vocabulary/social.json"),
    ),
    (Pack::Data, "data", include_str!("../vocabulary/data.json")),
    (Pack::Ops, "ops", include_str!("../vocabulary/ops.json")),
    (
        Pack::Visual,
        "visual",
        include_str!("../vocabulary/visual.json"),
    ),
    (
        Pack::Security,
        "security",
        include_str!("../vocabulary/security.json"),
    ),
];

/// Parses one vocabulary file.
pub(crate) fn parse(json: &str) -> Result<Vec<Cue>, serde_json::Error> {
    serde_json::from_str(json)
}

/// Every bundled cue with its pack, in file order. The data is checked by the
/// crate's tests, so a malformed file here is a build defect.
pub(crate) fn all() -> &'static [(Pack, Cue)] {
    static CUES: OnceLock<Vec<(Pack, Cue)>> = OnceLock::new();
    CUES.get_or_init(|| {
        FILES
            .iter()
            .flat_map(|(pack, name, json)| {
                parse(json)
                    .unwrap_or_else(|e| panic!("vocabulary/{name}.json: {e}"))
                    .into_iter()
                    .map(move |cue| (*pack, cue))
            })
            .collect()
    })
}

fn token_matches(token: &str, words: &[String]) -> bool {
    if token.contains('~') {
        let parts: Vec<&str> = token.split('~').collect();
        words.len() >= parts.len()
            && words.windows(parts.len()).any(|window| {
                parts
                    .iter()
                    .zip(window)
                    .all(|(part, word)| word_matches(part, word))
            })
    } else {
        words.iter().any(|word| word_matches(token, word))
    }
}

/// True when every token of `trigger` matches some word of the request.
pub(crate) fn trigger_matches(trigger: &str, words: &[String]) -> bool {
    let mut tokens = trigger.split_whitespace().peekable();
    tokens.peek().is_some() && tokens.all(|token| token_matches(token, words))
}

/// The token count of the most specific matching `when` trigger, or `None`
/// when the cue does not fire (no trigger matches, or an `unless` does).
pub(crate) fn fires(cue: &Cue, words: &[String]) -> Option<usize> {
    let best = cue
        .when
        .iter()
        .filter(|t| trigger_matches(t, words))
        .map(|t| t.split_whitespace().count())
        .max()?;
    (!cue.unless.iter().any(|t| trigger_matches(t, words))).then_some(best)
}

/// Cues that fire on `request` from `cues`, deduplicated by term, most
/// specific trigger first, then in order; at most `MAX_CUES`.
#[cfg(test)]
pub(crate) fn select_from<'a>(cues: &'a [(Pack, Cue)], request: &str) -> Vec<&'a Cue> {
    select_with(cues, request, None)
}

/// Trigger matches first; then, when a meaning index built over the same
/// `cues` is given, up to `meaning::MAX_ADDED` more cues whose similarity
/// clears `meaning::THRESHOLD`, best first. An `unless` trigger still vetoes.
pub(crate) fn select_with<'a>(
    cues: &'a [(Pack, Cue)],
    request: &str,
    meaning: Option<&crate::meaning::MeaningIndex>,
) -> Vec<&'a Cue> {
    let mut out = select_exact(cues, request);
    let Some(index) = meaning else {
        return out;
    };
    let words = words(request);
    let scores = index.scores(request);
    let mut ranked: Vec<(usize, f32)> = scores
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, s)| s >= crate::meaning::THRESHOLD)
        .collect();
    // Highest similarity first; ties keep file order, so the result is stable.
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut added = 0;
    for (i, _) in ranked {
        if out.len() == MAX_CUES || added == crate::meaning::MAX_ADDED {
            break;
        }
        let cue = &cues[i].1;
        if out.iter().any(|c| c.term.eq_ignore_ascii_case(&cue.term))
            || cue.unless.iter().any(|t| trigger_matches(t, &words))
        {
            continue;
        }
        out.push(cue);
        added += 1;
    }
    out
}

fn select_exact<'a>(cues: &'a [(Pack, Cue)], request: &str) -> Vec<&'a Cue> {
    let words = words(request);
    let mut hits: Vec<(usize, usize, &Cue)> = cues
        .iter()
        .enumerate()
        .filter_map(|(i, (_, cue))| fires(cue, &words).map(|n| (n, i, cue)))
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out: Vec<&Cue> = Vec::new();
    for (_, _, cue) in hits {
        if out.len() == MAX_CUES {
            break;
        }
        if !out.iter().any(|c| c.term.eq_ignore_ascii_case(&cue.term)) {
            out.push(cue);
        }
    }
    out
}

/// The matched cues for a Prompt-intent request. Perspectives that get no
/// vocabulary pack (Physician, Lawyer, Researcher, Custom) get no cues.
pub fn select_cues(request: &str, perspective: Perspective) -> Vec<&'static Cue> {
    select_cues_in(all(), request, perspective)
}

pub(crate) fn select_cues_in<'a>(
    cues: &'a [(Pack, Cue)],
    request: &str,
    perspective: Perspective,
) -> Vec<&'a Cue> {
    if matches!(
        perspective,
        Perspective::Physician
            | Perspective::Lawyer
            | Perspective::Researcher
            | Perspective::Custom
    ) {
        return Vec::new();
    }
    // The installed index is built over the bundled cues, so it only applies to them.
    let meaning = crate::meaning::installed();
    let meaning = meaning
        .as_deref()
        .filter(|_| std::ptr::eq(cues, all()));
    select_with(cues, request, meaning)
}

/// The cue block for the system text, or `None` when no cue matched.
pub fn cues_text(cues: &[&Cue], compact: bool) -> Option<String> {
    if cues.is_empty() {
        return None;
    }
    Some(if compact {
        let items: Vec<String> = cues
            .iter()
            .take(MAX_CUES_COMPACT)
            .map(|c| format!("{} ({})", c.term.trim(), c.means.trim()))
            .collect();
        format!("{HEADER_COMPACT} {}.", items.join("; "))
    } else {
        let mut text = HEADER_FULL.to_string();
        for c in cues.iter().take(MAX_CUES) {
            text.push_str(&format!("\n- {}: {}", c.term.trim(), c.means.trim()));
        }
        text
    })
}
