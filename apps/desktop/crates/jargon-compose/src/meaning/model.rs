//! A static embedding model in the model2vec format: a BERT-style WordPiece
//! tokenizer and one embedding row per token. A text's vector is the mean of
//! its tokens' rows, normalised. Rows are stored as int8 with one scale per
//! row, a quarter of the downloaded f32 size.

use std::collections::HashMap;
use std::fmt;

use serde::Deserialize;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

/// Why a model's files were rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// `tokenizer.json` is not a BERT-style WordPiece tokenizer this code reproduces.
    Tokenizer(String),
    /// `model.safetensors` does not hold one f32 `embeddings` matrix matching the vocabulary.
    Weights(String),
    /// The classifier is not one trained for this model and the bundled vocabulary.
    Head(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tokenizer(why) => write!(f, "meaning model tokenizer rejected: {why}"),
            Self::Weights(why) => write!(f, "meaning model weights rejected: {why}"),
            Self::Head(why) => write!(f, "meaning model classifier rejected: {why}"),
        }
    }
}

impl std::error::Error for ModelError {}

#[derive(Deserialize)]
struct TokenizerFile {
    normalizer: Option<serde_json::Value>,
    pre_tokenizer: Option<serde_json::Value>,
    model: WordPieceFile,
}

#[derive(Deserialize)]
struct WordPieceFile {
    #[serde(rename = "type")]
    kind: String,
    unk_token: String,
    continuing_subword_prefix: String,
    max_input_chars_per_word: usize,
    vocab: HashMap<String, u32>,
}

#[derive(Deserialize)]
struct TensorInfo {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

/// The loaded model.
pub struct StaticModel {
    vocab: HashMap<String, u32>,
    unk: u32,
    prefix: String,
    max_chars: usize,
    dims: usize,
    rows: Vec<i8>,
    scales: Vec<f32>,
}

impl fmt::Debug for StaticModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StaticModel")
            .field("vocab", &self.vocab.len())
            .field("dims", &self.dims)
            .finish()
    }
}

fn expect_type(
    value: &Option<serde_json::Value>,
    want: &str,
    what: &str,
) -> Result<(), ModelError> {
    let kind = value
        .as_ref()
        .and_then(|v| v.get("type"))
        .and_then(|v| v.as_str());
    if kind == Some(want) {
        Ok(())
    } else {
        Err(ModelError::Tokenizer(format!(
            "{what} is {kind:?}, expected {want}"
        )))
    }
}

impl StaticModel {
    /// Loads a model from the bytes of its `tokenizer.json` and `model.safetensors`.
    pub fn from_files(tokenizer_json: &[u8], safetensors: &[u8]) -> Result<Self, ModelError> {
        let tok: TokenizerFile = serde_json::from_slice(tokenizer_json)
            .map_err(|e| ModelError::Tokenizer(e.to_string()))?;
        expect_type(&tok.normalizer, "BertNormalizer", "normalizer")?;
        expect_type(&tok.pre_tokenizer, "BertPreTokenizer", "pre-tokenizer")?;
        let lowercase = tok
            .normalizer
            .as_ref()
            .and_then(|n| n.get("lowercase"))
            .and_then(|v| v.as_bool());
        if lowercase != Some(true) {
            return Err(ModelError::Tokenizer(
                "only lowercasing tokenizers are supported".into(),
            ));
        }
        let wp = tok.model;
        if wp.kind != "WordPiece" {
            return Err(ModelError::Tokenizer(format!(
                "model is {}, expected WordPiece",
                wp.kind
            )));
        }
        let unk = *wp.vocab.get(&wp.unk_token).ok_or_else(|| {
            ModelError::Tokenizer("unknown-token is missing from the vocabulary".into())
        })?;

        let header_len = safetensors
            .get(..8)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .and_then(|b| usize::try_from(u64::from_le_bytes(b)).ok())
            .ok_or_else(|| ModelError::Weights("file is too short".into()))?;
        let header = safetensors
            .get(8..8usize.saturating_add(header_len))
            .ok_or_else(|| ModelError::Weights("header runs past the end of the file".into()))?;
        let tensors: HashMap<String, serde_json::Value> =
            serde_json::from_slice(header).map_err(|e| ModelError::Weights(e.to_string()))?;
        let info: TensorInfo = tensors
            .get("embeddings")
            .cloned()
            .ok_or_else(|| ModelError::Weights("no `embeddings` tensor".into()))
            .and_then(|v| {
                serde_json::from_value(v).map_err(|e| ModelError::Weights(e.to_string()))
            })?;
        if info.dtype != "F32" || info.shape.len() != 2 {
            return Err(ModelError::Weights(format!(
                "`embeddings` is {} {:?}, expected a 2-D F32 matrix",
                info.dtype, info.shape
            )));
        }
        let (n_rows, dims) = (info.shape[0], info.shape[1]);
        if n_rows != wp.vocab.len()
            || dims == 0
            || wp.vocab.values().any(|&id| id as usize >= n_rows)
        {
            return Err(ModelError::Weights(format!(
                "{n_rows} rows do not match a vocabulary of {}",
                wp.vocab.len()
            )));
        }
        let base = 8 + header_len;
        let data = safetensors
            .get(base + info.data_offsets[0]..base + info.data_offsets[1])
            .filter(|d| d.len() == n_rows * dims * 4)
            .ok_or_else(|| ModelError::Weights("tensor data does not match its shape".into()))?;
        let mut rows = Vec::with_capacity(n_rows * dims);
        let mut scales = Vec::with_capacity(n_rows);
        let mut row = vec![0f32; dims];
        for r in 0..n_rows {
            for (d, value) in row.iter_mut().enumerate() {
                let at = (r * dims + d) * 4;
                *value = f32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]);
            }
            let max = row.iter().fold(0f32, |m, v| m.max(v.abs()));
            let scale = if max > 0.0 && max.is_finite() {
                max / 127.0
            } else {
                1.0
            };
            scales.push(scale);
            rows.extend(
                row.iter()
                    .map(|v| (v / scale).round().clamp(-127.0, 127.0) as i8),
            );
        }
        Ok(Self {
            vocab: wp.vocab,
            unk,
            prefix: wp.continuing_subword_prefix,
            max_chars: wp.max_input_chars_per_word,
            dims,
            rows,
            scales,
        })
    }

    pub fn dims(&self) -> usize {
        self.dims
    }

    /// Rows in the embedding table: one per token in the vocabulary.
    pub fn vocab_size(&self) -> usize {
        self.scales.len()
    }

    fn wordpiece(&self, word: &str, out: &mut Vec<u32>) {
        let chars: Vec<(usize, char)> = word.char_indices().collect();
        if chars.len() > self.max_chars {
            return;
        }
        let mut pieces = Vec::new();
        let mut start = 0;
        while start < chars.len() {
            let mut end = chars.len();
            let mut found = None;
            while start < end {
                let from = chars[start].0;
                let to = chars.get(end).map_or(word.len(), |c| c.0);
                let piece = if start == 0 {
                    word[from..to].to_string()
                } else {
                    format!("{}{}", self.prefix, &word[from..to])
                };
                if let Some(&id) = self.vocab.get(&piece) {
                    found = Some(id);
                    break;
                }
                end -= 1;
            }
            match found {
                Some(id) => pieces.push(id),
                // A word with any unmatched piece is the unknown token, which is dropped.
                None => return,
            }
            start = end;
        }
        out.extend(pieces.into_iter().filter(|&id| id != self.unk));
    }

    /// Token ids of `text`, unknown tokens dropped.
    pub fn token_ids(&self, text: &str) -> Vec<u32> {
        let mut ids = Vec::new();
        for word in pre_tokenize(text) {
            self.wordpiece(&word, &mut ids);
        }
        ids
    }

    /// The unit-length mean of the rows of `ids`, or `None` when there are none.
    pub fn embed_ids(&self, ids: &[u32]) -> Option<Vec<f32>> {
        if ids.is_empty() {
            return None;
        }
        let mut sum = vec![0f32; self.dims];
        for &id in ids {
            let r = id as usize;
            let scale = self.scales[r];
            for (s, q) in sum
                .iter_mut()
                .zip(&self.rows[r * self.dims..(r + 1) * self.dims])
            {
                *s += f32::from(*q) * scale;
            }
        }
        let norm = sum.iter().map(|v| v * v).sum::<f32>().sqrt();
        (norm > 0.0).then(|| sum.iter().map(|v| v / norm).collect())
    }

    /// The unit-length embedding of `text`, or `None` when no token is known.
    pub fn embed(&self, text: &str) -> Option<Vec<f32>> {
        self.embed_ids(&self.token_ids(text))
    }
}

const CJK: [(u32, u32); 8] = [
    (0x4E00, 0x9FFF),
    (0x3400, 0x4DBF),
    (0x20000, 0x2A6DF),
    (0x2A700, 0x2B73F),
    (0x2B740, 0x2B81F),
    (0x2B920, 0x2CEAF),
    (0xF900, 0xFAFF),
    (0x2F800, 0x2FA1F),
];
const CONTROL: [(u32, u32); 19] = [
    (0x0000, 0x0008),
    (0x000B, 0x000C),
    (0x000E, 0x001F),
    (0x007F, 0x009F),
    (0x00AD, 0x00AD),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206F),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0xFFFD, 0xFFFD),
    (0xE000, 0xF8FF),
    (0xF0000, 0x10FFFF),
];
const PUNCT: [(u32, u32); 29] = [
    (0x00A1, 0x00A1),
    (0x00A7, 0x00A7),
    (0x00AB, 0x00AB),
    (0x00B6, 0x00B7),
    (0x00BB, 0x00BB),
    (0x00BF, 0x00BF),
    (0x037E, 0x037E),
    (0x0387, 0x0387),
    (0x2010, 0x2027),
    (0x2030, 0x2043),
    (0x2045, 0x2051),
    (0x2053, 0x205E),
    (0x2E00, 0x2E4F),
    (0x3001, 0x3003),
    (0x3008, 0x3011),
    (0x3014, 0x301F),
    (0xFE10, 0xFE19),
    (0xFE30, 0xFE52),
    (0xFE54, 0xFE61),
    (0xFF01, 0xFF03),
    (0xFF05, 0xFF0A),
    (0xFF0C, 0xFF0F),
    (0xFF1A, 0xFF1B),
    (0xFF1F, 0xFF20),
    (0xFF3B, 0xFF3D),
    (0xFF3F, 0xFF3F),
    (0xFF5B, 0xFF5B),
    (0xFF5D, 0xFF5D),
    (0xFF5F, 0xFF65),
];

fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    let o = c as u32;
    ranges.iter().any(|&(a, b)| (a..=b).contains(&o))
}

fn is_ws(c: char) -> bool {
    c.is_whitespace()
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || in_ranges(c, &PUNCT)
}

/// Clean text, space out CJK ideographs, strip accents and lower-case.
fn normalize(text: &str) -> String {
    let mut spaced = String::with_capacity(text.len());
    for c in text.chars() {
        if is_ws(c) {
            spaced.push(' ');
        } else if in_ranges(c, &CONTROL) {
            continue;
        } else if in_ranges(c, &CJK) {
            spaced.push(' ');
            spaced.push(c);
            spaced.push(' ');
        } else {
            spaced.push(c);
        }
    }
    spaced
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

/// Words and single punctuation marks, as the BERT pre-tokenizer splits them.
pub(crate) fn pre_tokenize(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for c in normalize(text).chars() {
        if is_ws(c) {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else if is_punct(c) {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            words.push(c.to_string());
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}
