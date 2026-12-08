//! Meaning-based cue matching. Exact triggers miss requests that describe an
//! idea in other words; a local static embedding model compares the request
//! with each cue's example requests, definition and plain paraphrases and adds
//! the closest cues that clear a fixed threshold. Nothing leaves the device:
//! the model is a downloaded file the host loads and installs here, and with no
//! model installed cue selection is exactly the trigger matcher.

mod model;

use std::sync::{Arc, RwLock};

pub use model::{ModelError, StaticModel};

use crate::cues::Cue;
use crate::lexicon::{words, Pack};

/// Lowest similarity at which a cue is added by meaning.
pub const THRESHOLD: f32 = 0.70;
/// Most cues added by meaning to one request, after the trigger matches.
pub const MAX_ADDED: usize = 2;
/// Sizes of the sliding windows over the request's content words.
const WINDOWS: [usize; 2] = [3, 5];

/// Words that carry no meaning of their own in a dictated request.
const STOP: &[&str] = &[
    "a",
    "an",
    "the",
    "and",
    "or",
    "but",
    "so",
    "to",
    "of",
    "in",
    "on",
    "at",
    "for",
    "with",
    "by",
    "from",
    "it",
    "its",
    "this",
    "that",
    "these",
    "those",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "am",
    "i",
    "me",
    "my",
    "mine",
    "we",
    "us",
    "our",
    "ours",
    "you",
    "your",
    "yours",
    "they",
    "them",
    "their",
    "he",
    "she",
    "his",
    "her",
    "him",
    "can",
    "could",
    "should",
    "would",
    "will",
    "shall",
    "may",
    "might",
    "must",
    "just",
    "like",
    "really",
    "very",
    "some",
    "any",
    "thing",
    "things",
    "something",
    "stuff",
    "make",
    "makes",
    "making",
    "want",
    "wants",
    "need",
    "needs",
    "get",
    "gets",
    "got",
    "do",
    "does",
    "did",
    "done",
    "have",
    "has",
    "had",
    "um",
    "uh",
    "kind",
    "sort",
    "okay",
    "ok",
    "please",
    "also",
    "then",
    "there",
    "here",
    "as",
    "up",
    "out",
    "about",
    "into",
    "over",
    "more",
    "less",
    "much",
    "lot",
    "lots",
    "bit",
    "little",
    "one",
    "ones",
    "way",
    "how",
    "what",
    "which",
    "who",
    "whom",
    "whose",
    "why",
    "where",
    "let",
    "lets",
    "go",
    "going",
    "gonna",
    "wanna",
    "maybe",
    "actually",
    "basically",
    "pretty",
    "quite",
    "still",
    "even",
];

fn content(text: &str) -> Vec<String> {
    words(text)
        .into_iter()
        .filter(|w| !STOP.contains(&w.as_str()))
        .collect()
}

/// The parts of a request compared with the anchors: the whole request, each
/// clause, and short runs of its content words.
fn windows(text: &str) -> Vec<Vec<String>> {
    let mut out = vec![content(text)];
    for segment in text.split(['.', '!', '?', ';', ',']) {
        let mut clause = Vec::new();
        for w in words(segment) {
            if matches!(w.as_str(), "and" | "but" | "also") {
                out.push(std::mem::take(&mut clause));
            } else if !STOP.contains(&w.as_str()) {
                clause.push(w);
            }
        }
        out.push(clause);
    }
    let all = content(text);
    for n in WINDOWS {
        if all.len() > n {
            out.extend(all.windows(n).map(<[String]>::to_vec));
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// A loaded model with every bundled cue's anchors embedded.
pub struct MeaningIndex {
    id: String,
    model: StaticModel,
    dims: usize,
    anchors: Vec<f32>,
    owner: Vec<usize>,
    cue_count: usize,
}

impl std::fmt::Debug for MeaningIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeaningIndex")
            .field("id", &self.id)
            .field("anchors", &self.owner.len())
            .finish()
    }
}

impl MeaningIndex {
    /// Embeds the bundled vocabulary's anchors with `model`. `id` names the
    /// model for status and receipts.
    pub fn new(id: impl Into<String>, model: StaticModel) -> Self {
        Self::build(id, model, crate::cues::all())
    }

    pub(crate) fn build(id: impl Into<String>, model: StaticModel, cues: &[(Pack, Cue)]) -> Self {
        let dims = model.dims();
        let mut anchors = Vec::new();
        let mut owner = Vec::new();
        for (i, (_, cue)) in cues.iter().enumerate() {
            let texts = cue
                .examples
                .iter()
                .chain(std::iter::once(&cue.means))
                .chain(&cue.plain);
            for text in texts {
                if let Some(v) = model.embed(&content(text).join(" ")) {
                    anchors.extend(v);
                    owner.push(i);
                }
            }
        }
        Self {
            id: id.into(),
            model,
            dims,
            anchors,
            owner,
            cue_count: cues.len(),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The `n` bundled cues most similar to `request`, best first, for
    /// diagnostics. Only meaningful for an index made with [`MeaningIndex::new`].
    pub fn closest(&self, request: &str, n: usize) -> Vec<(&'static str, f32)> {
        let all = crate::cues::all();
        let mut ranked: Vec<(usize, f32)> = self.scores(request).into_iter().enumerate().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked
            .into_iter()
            .take(n)
            .filter_map(|(i, s)| all.get(i).map(|(_, c)| (c.term.as_str(), s)))
            .collect()
    }

    /// Each cue's best similarity to any window of `request` (`-1` when nothing compares).
    pub(crate) fn scores(&self, request: &str) -> Vec<f32> {
        let mut best = vec![-1f32; self.cue_count];
        let windows: Vec<Vec<f32>> = windows(request)
            .iter()
            .filter_map(|w| self.model.embed(&w.join(" ")))
            .collect();
        for (k, anchor) in self.anchors.chunks_exact(self.dims).enumerate() {
            let cue = self.owner[k];
            for w in &windows {
                let s: f32 = w.iter().zip(anchor).map(|(a, b)| a * b).sum();
                if s > best[cue] {
                    best[cue] = s;
                }
            }
        }
        best
    }
}

static INSTALLED: RwLock<Option<Arc<MeaningIndex>>> = RwLock::new(None);

/// Makes `index` the one every later compilation uses.
pub fn install(index: Arc<MeaningIndex>) {
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = Some(index);
}

/// Turns meaning matching off: cue selection is the trigger matcher alone.
pub fn uninstall() {
    *INSTALLED.write().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The installed index, if any.
pub fn installed() -> Option<Arc<MeaningIndex>> {
    INSTALLED.read().unwrap_or_else(|e| e.into_inner()).clone()
}
