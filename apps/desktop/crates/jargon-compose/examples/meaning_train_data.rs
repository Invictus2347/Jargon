//! Writes the vectors a meaning classifier is trained and measured on, made by
//! the same code the app classifies requests with:
//! `cargo run --release -p jargon-compose --example meaning_train_data -- MODEL_DIR CASES_JSON OUT_DIR`.
//! Training rows are every bundled cue's examples, definition and plain
//! paraphrases, its non-examples and the cases marked `train`; the cases marked
//! `test` are written apart. `eval/jargon/meaning/train_head.py` reads OUT_DIR.
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use jargon_compose::meaning::{self, StaticModel};
use serde_json::{json, Value};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, cases, out] = args.as_slice() else {
        return Err("usage: meaning_train_data MODEL_DIR CASES_JSON OUT_DIR".into());
    };
    let dir = PathBuf::from(dir);
    let out = PathBuf::from(out);
    let model = StaticModel::from_files(
        &fs::read(dir.join("tokenizer.json"))?,
        &fs::read(dir.join("model.safetensors"))?,
    )?;
    let names = meaning::cue_names();
    let none = names.len();
    let index: HashMap<&str, usize> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let mut train: Vec<(usize, &str)> = meaning::training_texts()
        .into_iter()
        .map(|(label, text)| (label.unwrap_or(none), text))
        .collect();
    let cases: Value = serde_json::from_slice(&fs::read(cases)?)?;
    let cases = cases["cases"].as_array().ok_or("CASES_JSON has no cases")?;
    let mut test: Vec<(usize, &str, &str)> = Vec::new();
    for case in cases {
        let text = case["input"].as_str().ok_or("case without input")?;
        let label = match case["expect"].as_str() {
            Some("fire") => {
                let name = format!(
                    "{}/{}",
                    case["pack"].as_str().unwrap_or_default(),
                    case["term"].as_str().unwrap_or_default()
                );
                *index
                    .get(name.as_str())
                    .ok_or(format!("unknown cue {name}"))?
            }
            _ => none,
        };
        match case["split"].as_str() {
            Some("train") => train.push((label, text)),
            Some("test") => test.push((label, text, case["expect"].as_str().unwrap_or_default())),
            other => return Err(format!("case split {other:?}").into()),
        }
    }
    fs::create_dir_all(&out)?;
    let write = |name: &str, texts: &mut dyn Iterator<Item = &str>| -> std::io::Result<Vec<bool>> {
        let mut bytes = Vec::new();
        let mut known = Vec::new();
        for text in texts {
            let v = meaning::request_vector(&model, text);
            known.push(v.is_some());
            for x in v.unwrap_or_else(|| vec![0.0; model.dims()]) {
                bytes.extend(x.to_le_bytes());
            }
        }
        fs::write(out.join(name), bytes)?;
        Ok(known)
    };
    let train_known = write("train.f32", &mut train.iter().map(|t| t.1))?;
    let test_known = write("test.f32", &mut test.iter().map(|t| t.1))?;
    let digest: String = meaning::vocabulary_digest()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let meta = json!({
        "vocab_size": model.vocab_size(),
        "dims": model.dims(),
        "digest": digest,
        "cues": names,
        "train_labels": train.iter().map(|t| t.0).collect::<Vec<_>>(),
        "train_known": train_known,
        "test_labels": test.iter().map(|t| t.0).collect::<Vec<_>>(),
        "test_expect": test.iter().map(|t| t.2).collect::<Vec<_>>(),
        "test_known": test_known,
    });
    fs::write(out.join("meta.json"), serde_json::to_vec(&meta)?)?;
    eprintln!(
        "{} training rows, {} test rows, {} cues",
        train.len(),
        test.len(),
        none
    );
    Ok(())
}
