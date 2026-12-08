//! Meaning-based cue matching. Exact triggers miss requests that describe an
//! idea in other words. A local static embedding model turns the request into
//! one vector, and a classifier trained for that model on every cue's example
//! requests, definition and plain paraphrases (against requests that should
//! get no term) gives each cue a probability. The most likely cue is added when
//! it clears the classifier's threshold. Nothing leaves the device: the model
//! is a downloaded file the host loads and installs here, and with no model
//! installed cue selection is exactly the trigger matcher.

pub(crate) mod head;
mod model;

use std::sync::{Arc, OnceLock, RwLock};

use sha2::{Digest, Sha256};

pub use model::{ModelError, StaticModel};

use crate::cues::Cue;
use crate::lexicon::{words, Pack};
use head::Head;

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

/// The vector a request is classified by: its content words, embedded.
/// `None` when the request has no content word the model knows.
pub fn request_vector(model: &StaticModel, text: &str) -> Option<Vec<f32>> {
    model.embed(&content(text).join(" "))
}

/// Identifies the training data the bundled cues give a classifier: each
/// cue's term, definition, examples, plain paraphrases and non-examples, in
/// order. A classifier trained on other data is refused.
pub fn vocabulary_digest() -> [u8; 32] {
    static DIGEST: OnceLock<[u8; 32]> = OnceLock::new();
    *DIGEST.get_or_init(|| digest(crate::cues::all()))
}

pub(crate) fn digest(cues: &[(Pack, Cue)]) -> [u8; 32] {
    let mut h = Sha256::new();
    for (_, cue) in cues {
        for field in [
            std::slice::from_ref(&cue.term),
            std::slice::from_ref(&cue.means),
            &cue.examples,
            &cue.plain,
            &cue.non_examples,
        ] {
            for text in field {
                h.update(text.as_bytes());
                h.update([0]);
            }
            h.update([1]);
        }
    }
    h.finalize().into()
}

/// The bundled cues' training texts for a classifier: `Some(i)` for the
/// examples, definition and plain paraphrases of the `i`th cue, `None` for
/// its non-examples, which should get no term.
pub fn training_texts() -> Vec<(Option<usize>, &'static str)> {
    let mut out = Vec::new();
    for (i, (_, cue)) in crate::cues::all().iter().enumerate() {
        for text in cue
            .examples
            .iter()
            .chain(std::iter::once(&cue.means))
            .chain(&cue.plain)
        {
            out.push((Some(i), text.as_str()));
        }
        out.extend(cue.non_examples.iter().map(|t| (None, t.as_str())));
    }
    out
}

/// Each bundled cue as `pack/term`, in the order [`training_texts`] numbers them.
pub fn cue_names() -> Vec<String> {
    crate::cues::FILES
        .iter()
        .flat_map(|(_, name, json)| {
            crate::cues::parse(json)
                .unwrap_or_default()
                .into_iter()
                .map(move |cue| format!("{name}/{}", cue.term))
        })
        .collect()
}

/// Encodes a classifier for `model` over the bundled cues: `bias` and `scale`
/// hold one value per cue plus a last for "no term", `weights` one int8 row of
/// the model's dims per class. The trainer writes this layout; tests use it
/// for synthetic classifiers.
pub fn encode_head(
    model: &StaticModel,
    threshold: f32,
    bias: &[f32],
    scale: &[f32],
    weights: &[i8],
) -> Vec<u8> {
    head::encode(
        model.vocab_size(),
        model.dims(),
        &vocabulary_digest(),
        threshold,
        bias,
        scale,
        weights,
    )
}

/// Checks that `head` is a classifier trained on the bundled vocabulary for a
/// model with `vocab_size` rows of `dims`, without loading the model.
pub fn check_head(head: &[u8], vocab_size: usize, dims: usize) -> Result<(), ModelError> {
    Head::parse(
        head,
        vocab_size,
        dims,
        &vocabulary_digest(),
        crate::cues::all().len(),
    )
    .map(|_| ())
    .map_err(ModelError::Head)
}

/// A loaded model with the classifier trained for it.
pub struct MeaningIndex {
    id: String,
    model: StaticModel,
    head: Head,
}

impl std::fmt::Debug for MeaningIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeaningIndex")
            .field("id", &self.id)
            .field("threshold", &self.head.threshold)
            .finish()
    }
}

impl MeaningIndex {
    /// Pairs `model` with `head`, the classifier trained for it on the bundled
    /// vocabulary. `id` names the model for status and receipts.
    pub fn new(id: impl Into<String>, model: StaticModel, head: &[u8]) -> Result<Self, ModelError> {
        Self::build(
            id,
            model,
            head,
            &vocabulary_digest(),
            crate::cues::all().len(),
        )
    }

    pub(crate) fn build(
        id: impl Into<String>,
        model: StaticModel,
        head: &[u8],
        digest: &[u8; 32],
        cue_count: usize,
    ) -> Result<Self, ModelError> {
        let head = Head::parse(head, model.vocab_size(), model.dims(), digest, cue_count)
            .map_err(ModelError::Head)?;
        Ok(Self {
            id: id.into(),
            model,
            head,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The `n` bundled cues most likely for `request`, best first, for
    /// diagnostics. Only meaningful for an index made with [`MeaningIndex::new`].
    pub fn closest(&self, request: &str, n: usize) -> Vec<(&'static str, f32)> {
        let all = crate::cues::all();
        let mut ranked: Vec<(usize, f32)> = self
            .cue_probabilities(request)
            .into_iter()
            .enumerate()
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked
            .into_iter()
            .take(n)
            .filter_map(|(i, s)| all.get(i).map(|(_, c)| (c.term.as_str(), s)))
            .collect()
    }

    /// Each cue's probability for `request` (the "no term" class left out);
    /// all zero when the request has no content word the model knows.
    pub(crate) fn cue_probabilities(&self, request: &str) -> Vec<f32> {
        let cues = self.head.cues();
        match request_vector(&self.model, request) {
            Some(x) => {
                let mut p = self.head.probabilities(&x);
                p.truncate(cues);
                p
            }
            None => vec![0.0; cues],
        }
    }

    /// The most likely cue for `request` when its probability clears the
    /// classifier's threshold.
    pub(crate) fn best(&self, request: &str) -> Option<usize> {
        let p = self.cue_probabilities(request);
        let (i, &top) = p
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(&a.0)))?;
        (top >= self.head.threshold).then_some(i)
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
