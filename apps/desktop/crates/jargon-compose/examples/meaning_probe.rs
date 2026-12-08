//! Prints the closest cues for each line of stdin using a downloaded meaning
//! model: `cargo run --release -p jargon-compose --example meaning_probe -- MODEL_DIR < requests.txt`.
//! With `--vectors`, prints the first values of each line's embedding instead.
use std::io::BufRead;
use std::sync::Arc;

use jargon_compose::meaning::{MeaningIndex, StaticModel};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(
        args.next()
            .ok_or("usage: meaning_probe MODEL_DIR [--vectors]")?,
    );
    let vectors = args.next().as_deref() == Some("--vectors");
    let started = std::time::Instant::now();
    let model = StaticModel::from_files(
        &std::fs::read(dir.join("tokenizer.json"))?,
        &std::fs::read(dir.join("model.safetensors"))?,
    )?;
    let loaded = started.elapsed();
    if vectors {
        for line in std::io::stdin().lock().lines() {
            let line = line?;
            let ids = model.token_ids(&line);
            let v = model.embed(&line).unwrap_or_default();
            let head: Vec<String> = v.iter().take(6).map(|x| format!("{x:.5}")).collect();
            println!("{ids:?}\t{}", head.join(" "));
        }
        return Ok(());
    }
    let index = Arc::new(MeaningIndex::new("probe", model));
    eprintln!("loaded {loaded:?}, indexed {:?}", started.elapsed());
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let t = std::time::Instant::now();
        let top = index.closest(&line, 3);
        let took = t.elapsed();
        let shown: Vec<String> = top
            .iter()
            .map(|(term, s)| format!("{term} {s:.3}"))
            .collect();
        println!("{took:?}\t{line}\t{}", shown.join(" | "));
    }
    Ok(())
}
