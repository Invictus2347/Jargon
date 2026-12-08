//! Prints the most likely cues for each line of stdin using a downloaded
//! meaning model and its classifier:
//! `cargo run --release -p jargon-compose --example meaning_probe -- MODEL_DIR HEAD_FILE < requests.txt`.
//! With `--vectors` in place of `HEAD_FILE`, prints each line's token ids and
//! the first values of its embedding instead.
use std::io::BufRead;

use jargon_compose::meaning::{MeaningIndex, StaticModel};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: meaning_probe MODEL_DIR (HEAD_FILE | --vectors)";
    let dir = std::path::PathBuf::from(args.next().ok_or(usage)?);
    let head = args.next().ok_or(usage)?;
    let started = std::time::Instant::now();
    let model = StaticModel::from_files(
        &std::fs::read(dir.join("tokenizer.json"))?,
        &std::fs::read(dir.join("model.safetensors"))?,
    )?;
    let loaded = started.elapsed();
    if head == "--vectors" {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            let ids = model.token_ids(&line);
            let v = model.embed(&line).unwrap_or_default();
            let head: Vec<String> = v.iter().take(6).map(|x| format!("{x:.5}")).collect();
            println!("{ids:?}\t{}", head.join(" "));
        }
        return Ok(());
    }
    let index = MeaningIndex::new("probe", model, &std::fs::read(head)?)?;
    eprintln!("loaded {loaded:?}");
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let t = std::time::Instant::now();
        let top = index.closest(&line, 3);
        let took = t.elapsed();
        let shown: Vec<String> = top
            .iter()
            .map(|(term, p)| format!("{term} {p:.3}"))
            .collect();
        println!("{took:?}\t{line}\t{}", shown.join(" | "));
    }
    Ok(())
}
