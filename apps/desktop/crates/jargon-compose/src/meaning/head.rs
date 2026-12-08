//! A trained classifier over one model's request vectors: one row per bundled
//! cue plus a last row for "no term". Softmax over the rows gives each cue's
//! probability. Trained offline by `eval/jargon/meaning/train_head.py`.
//!
//! File layout, little-endian: `JMH1`, model rows (u32), model dims (u32),
//! vocabulary digest (32 bytes), threshold (f32), classes (u32), then per
//! class a bias (f32), then per class a scale (f32), then the int8 weights,
//! one row of `dims` per class. A class's logit is `bias + scale * (w . x)`.

const MAGIC: &[u8; 4] = b"JMH1";
const HEADER: usize = 4 + 4 + 4 + 32 + 4 + 4;

pub(crate) struct Head {
    pub(crate) threshold: f32,
    classes: usize,
    dims: usize,
    bias: Vec<f32>,
    scale: Vec<f32>,
    weights: Vec<i8>,
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(bytes: &[u8], at: usize) -> Option<f32> {
    u32_at(bytes, at).map(f32::from_bits)
}

impl Head {
    /// Reads a head and checks it was trained for a model of this shape and
    /// for these cues.
    pub(crate) fn parse(
        bytes: &[u8],
        model_rows: usize,
        dims: usize,
        digest: &[u8; 32],
        cue_count: usize,
    ) -> Result<Self, String> {
        let short = || "file is too short".to_string();
        if bytes.get(..4) != Some(MAGIC.as_slice()) {
            return Err("not a classifier file".into());
        }
        let rows = u32_at(bytes, 4).ok_or_else(short)? as usize;
        let head_dims = u32_at(bytes, 8).ok_or_else(short)? as usize;
        if rows != model_rows || head_dims != dims {
            return Err(format!(
                "trained for a {rows}x{head_dims} model, not this {model_rows}x{dims} one"
            ));
        }
        if bytes.get(12..44) != Some(digest.as_slice()) {
            return Err("trained on a different vocabulary; retrain it".into());
        }
        let threshold = f32_at(bytes, 44).ok_or_else(short)?;
        if !(threshold > 0.0 && threshold <= 1.0) {
            return Err("threshold is outside (0, 1]".into());
        }
        let classes = u32_at(bytes, 48).ok_or_else(short)? as usize;
        if classes != cue_count + 1 {
            return Err(format!(
                "has {classes} classes for {cue_count} cues plus none"
            ));
        }
        let floats = |at: usize| -> Result<Vec<f32>, String> {
            (0..classes)
                .map(|i| f32_at(bytes, at + 4 * i).ok_or_else(short))
                .collect()
        };
        let bias = floats(HEADER)?;
        let scale = floats(HEADER + 4 * classes)?;
        let start = HEADER + 8 * classes;
        let weights: Vec<i8> = bytes
            .get(start..)
            .ok_or_else(short)?
            .iter()
            .map(|&b| b as i8)
            .collect();
        if weights.len() != classes * dims {
            return Err("weights do not match the classes and dims".into());
        }
        if bias.iter().chain(&scale).any(|v| !v.is_finite()) {
            return Err("holds a value that is not finite".into());
        }
        Ok(Self {
            threshold,
            classes,
            dims,
            bias,
            scale,
            weights,
        })
    }

    /// Classes other than "no term": one per cue.
    pub(crate) fn cues(&self) -> usize {
        self.classes - 1
    }

    /// Each class's probability for vector `x`; the last is "no term".
    pub(crate) fn probabilities(&self, x: &[f32]) -> Vec<f32> {
        let logits: Vec<f32> = (0..self.classes)
            .map(|c| {
                let row = &self.weights[c * self.dims..(c + 1) * self.dims];
                let dot: f32 = row.iter().zip(x).map(|(&w, &v)| f32::from(w) * v).sum();
                self.bias[c] + self.scale[c] * dot
            })
            .collect();
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let exp: Vec<f32> = logits.iter().map(|l| (l - max).exp()).collect();
        let total: f32 = exp.iter().sum();
        exp.into_iter().map(|e| e / total).collect()
    }
}

/// Writes a head in the layout [`Head::parse`] reads.
pub(crate) fn encode(
    model_rows: usize,
    dims: usize,
    digest: &[u8; 32],
    threshold: f32,
    bias: &[f32],
    scale: &[f32],
    weights: &[i8],
) -> Vec<u8> {
    let classes = bias.len();
    let mut out = Vec::with_capacity(HEADER + 8 * classes + weights.len());
    out.extend(MAGIC);
    for n in [model_rows, dims] {
        out.extend(u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
    }
    out.extend(digest);
    out.extend(threshold.to_le_bytes());
    out.extend(u32::try_from(classes).unwrap_or(u32::MAX).to_le_bytes());
    for v in bias.iter().chain(scale) {
        out.extend(v.to_le_bytes());
    }
    out.extend(weights.iter().map(|&w| w as u8));
    out
}
