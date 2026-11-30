//! Explicit synthetic model evaluation; no private user content in persisted output.
use jargon_bundled_rewrite::*;
use jargon_compose::*;
use std::path::Path;
mod support;
use support::request;
#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() < 6 {
        return Err(
            "usage: offline_fixture ROOT WORKER MODEL_ID RUNTIME_ARCHIVE MODEL_FILE [download]"
                .into(),
        );
    }
    let gate = SharedInferenceGate::new();
    let service = BundledRewriteService::with_worker_executable(&args[1], &args[2], gate.clone())?;
    let id = &args[3];
    if !service
        .snapshot()?
        .models
        .iter()
        .any(|m| m.id == *id && m.installed)
    {
        if args.get(6).is_some_and(|s| s == "download") {
            service
                .install_download(id, &CancellationToken::new(), |_| {})
                .await?;
        } else {
            service
                .import_files(
                    id,
                    Path::new(&args[4]),
                    Path::new(&args[5]),
                    &CancellationToken::new(),
                    |_| {},
                )
                .await?;
        }
    }
    service.select(id)?;
    eprintln!("stage: loading");
    let start = std::time::Instant::now();
    let loaded = match service.load(CancellationToken::new()).await {
        Ok(v) => v,
        Err(e) => {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"scope":"synthetic failed load","error":e.to_string(),"snapshot":service.snapshot()?})
                )?
            );
            return Err(e.into());
        }
    };
    let load_ms = start.elapsed().as_millis();
    eprintln!("stage: loaded");
    let mut outputs = vec![];
    for text in [
        "Please keep the bottm bar visible.",
        "Thank you.",
        "Tell Sam I might finish Friday, but don't promise it.",
    ] {
        eprintln!("stage: composing synthetic fixture");
        let r = request(service.connection()?, text.into());
        let identity = r.identity.clone();
        let policy = r.policy.clone();
        let begin = std::time::Instant::now();
        let LocalPreparation::Prepared(prepared) = service
            .prepare(r, &identity, &policy, CancellationToken::new())
            .await?
        else {
            return Err("unexpected bypass".into());
        };
        let response = service.dispatch(*prepared).await?;
        let tokens = response.tokens.clone();
        let result = match response.validate(&identity, &policy, &NoCapabilities) {
            Ok(v) => {
                serde_json::json!({"status":"validated","result":v.result,"finalText":v.final_text,"receipt":v.receipt})
            }
            Err(e) => serde_json::json!({"status":"rejected","error":e.to_string()}),
        };
        outputs.push(serde_json::json!({"syntheticOriginal":text,"result":result,"tokens":tokens,"totalMs":begin.elapsed().as_millis()}));
    }
    let before = service.snapshot()?;
    let unload_start = std::time::Instant::now();
    service.unload()?;
    let unload_ms = unload_start.elapsed().as_millis();
    let after = service.snapshot()?;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"scope":"real owned offline child; synthetic fixtures only; broad semantic quality experimental","catalog":service.catalog(),"loadMs":load_ms,"loaded":loaded,"outputs":outputs,"beforeUnload":before,"unloadMs":unload_ms,"afterUnload":after,"heavyGateReleased":gate.active()?.is_none()})
        )?
    );
    Ok(())
}
