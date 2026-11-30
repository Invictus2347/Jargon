//! Fits the request byte limit while stressing exact tokenizer context accounting.
use jargon_bundled_rewrite::*;
mod support;
#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 4 {
        return Err("usage: window_fixture ROOT WORKER MODEL_ID".into());
    }
    let service = BundledRewriteService::with_worker_executable(
        &args[1],
        &args[2],
        SharedInferenceGate::new(),
    )?;
    service.select(&args[3])?;
    service.load(CancellationToken::new()).await?;
    let text = "𓀀".repeat(3900);
    let bytes = text.len();
    let request = support::request(service.connection()?, text);
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let error = match service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await
    {
        Ok(_) => return Err("unexpected acceptance".into()),
        Err(e) => e,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"scope":"real pinned tokenizer, synthetic rare Unicode text within16384-byte limit","requestBytes":bytes,"error":error.to_string(),"generationDispatched":false})
        )?
    );
    service.unload()?;
    Ok(())
}
