//! Meaning layer: a synthetic model and classifier, so these run offline.
use crate::cues::{select_with, Cue};
use crate::lexicon::Pack;
use crate::meaning::{self, MeaningIndex, ModelError, StaticModel};
use serde_json::json;

const WORDS: [&str; 7] = [
    "[PAD]", "[UNK]", "cache", "jump", "color", "stock", "memory",
];

/// Three dims: "cache" and "memory" point one way, "jump" another, "color" a third.
fn model() -> StaticModel {
    let vocab: serde_json::Map<String, serde_json::Value> = WORDS
        .iter()
        .enumerate()
        .map(|(i, w)| ((*w).to_string(), json!(i)))
        .collect();
    let tokenizer = json!({
        "normalizer": {"type": "BertNormalizer", "lowercase": true},
        "pre_tokenizer": {"type": "BertPreTokenizer"},
        "model": {
            "type": "WordPiece",
            "unk_token": "[UNK]",
            "continuing_subword_prefix": "##",
            "max_input_chars_per_word": 100,
            "vocab": vocab,
        },
    });
    let rows: [[f32; 3]; 7] = [
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ];
    let data: Vec<u8> = rows
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let header = json!({"embeddings": {
        "dtype": "F32", "shape": [7, 3], "data_offsets": [0, data.len()],
    }})
    .to_string();
    let mut weights = (header.len() as u64).to_le_bytes().to_vec();
    weights.extend(header.as_bytes());
    weights.extend(data);
    StaticModel::from_files(&serde_json::to_vec(&tokenizer).unwrap(), &weights).unwrap()
}

fn cue(term: &str, when: &[&str], unless: &[&str]) -> (Pack, Cue) {
    (
        Pack::Software,
        Cue {
            term: term.into(),
            means: format!("means {term}"),
            when: when.iter().map(|s| s.to_string()).collect(),
            unless: unless.iter().map(|s| s.to_string()).collect(),
            examples: vec![format!("an example of {term}")],
            non_examples: Vec::new(),
            plain: vec![format!("{term} in other words")],
        },
    )
}

fn cues() -> Vec<(Pack, Cue)> {
    vec![
        cue("memoization", &["memoiz*"], &[]),
        cue("coyote time", &["coyote*"], &["stock*"]),
    ]
}

/// Memoization follows dim 0, coyote time dim 1, "no term" dim 2.
fn head(cues: &[(Pack, Cue)], threshold: f32, scale: f32) -> Vec<u8> {
    let w: Vec<i8> = vec![127, 0, 0, 0, 127, 0, 0, 0, 127];
    meaning::head::encode(
        7,
        3,
        &meaning::digest(cues),
        threshold,
        &[0.0; 3],
        &[scale; 3],
        &w,
    )
}

fn index(cues: &[(Pack, Cue)], threshold: f32, scale: f32) -> MeaningIndex {
    MeaningIndex::build(
        "synthetic",
        model(),
        &head(cues, threshold, scale),
        &meaning::digest(cues),
        cues.len(),
    )
    .unwrap()
}

fn terms(selected: &[&Cue]) -> Vec<String> {
    selected.iter().map(|c| c.term.clone()).collect()
}

#[test]
fn meaning_adds_the_most_likely_cue_when_no_trigger_matched() {
    let cues = cues();
    let index = index(&cues, 0.5, 0.1);
    assert_eq!(
        terms(&select_with(
            &cues,
            "remember the cache results",
            Some(&index)
        )),
        ["memoization"]
    );
    assert!(select_with(&cues, "remember the cache results", None).is_empty());
}

#[test]
fn meaning_never_repeats_a_trigger_match_and_adds_at_most_one() {
    let cues = cues();
    let index = index(&cues, 0.5, 0.1);
    // The trigger names coyote time; the classifier also favours it.
    assert_eq!(
        terms(&select_with(&cues, "coyote jump", Some(&index))),
        ["coyote time"]
    );
    // The trigger names memoization; the classifier adds coyote time.
    assert_eq!(
        terms(&select_with(&cues, "memoize the jump", Some(&index))),
        ["memoization", "coyote time"]
    );
}

#[test]
fn an_unless_trigger_vetoes_a_meaning_match() {
    let cues = cues();
    let index = index(&cues, 0.5, 0.1);
    assert!(select_with(&cues, "jump jump jump stock", Some(&index)).is_empty());
}

#[test]
fn nothing_is_added_below_the_threshold_or_without_known_words() {
    let cues = cues();
    // Logits 1.27, 0, 0: memoization's probability is about 0.64.
    assert!(select_with(&cues, "cache", Some(&index(&cues, 0.7, 0.01))).is_empty());
    assert_eq!(
        terms(&select_with(&cues, "cache", Some(&index(&cues, 0.6, 0.01)))),
        ["memoization"]
    );
    let sure = index(&cues, 0.5, 0.1);
    assert!(select_with(&cues, "pick a color", Some(&sure)).is_empty());
    assert!(select_with(&cues, "the and of", Some(&sure)).is_empty());
    assert!(select_with(&cues, "zebra", Some(&sure)).is_empty());
}

#[test]
fn a_classifier_for_another_model_or_vocabulary_is_refused() {
    let cues = cues();
    let digest = meaning::digest(&cues);
    let build =
        |bytes: &[u8]| MeaningIndex::build("synthetic", model(), bytes, &digest, cues.len());
    let w = vec![0i8; 9];
    let encode = |rows, dims, d: &[u8; 32], th, classes: usize| {
        meaning::head::encode(
            rows,
            dims,
            d,
            th,
            &vec![0.0; classes],
            &vec![1.0; classes],
            &w,
        )
    };
    assert!(build(&encode(7, 3, &digest, 0.5, 3)).is_ok());
    for bad in [
        encode(8, 3, &digest, 0.5, 3),
        encode(7, 4, &digest, 0.5, 3),
        encode(7, 3, &[0; 32], 0.5, 3),
        encode(7, 3, &digest, 0.0, 3),
        encode(7, 3, &digest, f32::NAN, 3),
        encode(7, 3, &digest, 0.5, 4),
        b"nope".to_vec(),
        Vec::new(),
    ] {
        assert!(matches!(build(&bad), Err(ModelError::Head(_))));
    }
    let mut short = encode(7, 3, &digest, 0.5, 3);
    short.pop();
    assert!(matches!(build(&short), Err(ModelError::Head(_))));
}

#[test]
fn the_digest_follows_training_text_but_not_triggers() {
    let cues = cues();
    let base = meaning::digest(&cues);
    let mut triggers = cues.clone();
    triggers[0].1.when.push("cache* result*".into());
    assert_eq!(meaning::digest(&triggers), base);
    let mut plain = cues.clone();
    plain[1]
        .1
        .plain
        .push("a grace period after the ledge".into());
    assert_ne!(meaning::digest(&plain), base);
}

#[test]
fn bundled_training_texts_cover_every_cue() {
    let names = meaning::cue_names();
    assert_eq!(names.len(), crate::cues::all().len());
    let texts = meaning::training_texts();
    for (i, name) in names.iter().enumerate() {
        let n = texts.iter().filter(|(label, _)| *label == Some(i)).count();
        assert!(n >= 3, "{name} has {n} training texts");
    }
    for (_, cue) in crate::cues::all() {
        assert!(
            cue.plain.len() >= 3,
            "{} has too few plain paraphrases",
            cue.term
        );
    }
}
