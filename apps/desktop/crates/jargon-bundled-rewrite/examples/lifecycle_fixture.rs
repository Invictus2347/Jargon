//! Synthetic live-process cancellation and oversized-input checks; never runs with user text.
use jargon_bundled_rewrite::*;
use std::{
    os::unix::fs::PermissionsExt,
    time::{Duration, Instant},
};
mod support;

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 4 {
        return Err("usage: lifecycle_fixture ROOT WORKER MODEL_ID".into());
    }
    let gate = SharedInferenceGate::new();
    let service = BundledRewriteService::with_worker_executable(&args[1], &args[2], gate.clone())?;
    service.select(&args[3])?;
    let cancellation = CancellationToken::new();
    let clone = service.clone();
    let c = cancellation.clone();
    let loading = tokio::spawn(async move { clone.load(c).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let cancel_start = Instant::now();
    service.cancel_current()?;
    let load_cancel = loading.await?.err().ok_or("load unexpectedly succeeded")?;
    let load_cancel_ms = cancel_start.elapsed().as_millis();
    if service.snapshot()?.loaded_model_id.is_some() || gate.active()?.is_some() {
        return Err("cancelled load retained engine".into());
    }
    service.load(CancellationToken::new()).await?;
    let request = support::request(
        service.connection()?,
        "Please keep the bottm bar visible.".into(),
    );
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let LocalPreparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await?
    else {
        return Err("unexpected bypass".into());
    };
    let clone = service.clone();
    let generation = tokio::spawn(async move { clone.dispatch(*prepared).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let cancel_start = Instant::now();
    service.cancel_current()?;
    let generation_error = match generation.await? {
        Ok(_) => return Err("generation unexpectedly escaped cancellation".into()),
        Err(e) => e,
    };
    let generation_cancel_ms = cancel_start.elapsed().as_millis();
    if service.snapshot()?.loaded_model_id.is_some() || gate.active()?.is_some() {
        return Err("cancelled generation retained engine".into());
    }
    service.load(CancellationToken::new()).await?;
    let request = support::request(service.connection()?, "unchanged text ".repeat(14000));
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let overflow = match service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await
    {
        Ok(_) => return Err("overflow unexpectedly accepted".into()),
        Err(e) => e,
    };
    service.unload()?;
    drop(service);
    let temp = tempfile::tempdir_in("/private/tmp")?;
    let hang = temp.path().join("hang");
    std::fs::write(&hang, "#!/bin/sh\nexec /bin/sleep 120\n")?;
    std::fs::set_permissions(&hang, std::fs::Permissions::from_mode(0o700))?;
    let service = BundledRewriteService::with_worker_executable(&args[1], hang, gate.clone())?;
    service.select(&args[3])?;
    let start = Instant::now();
    let timeout = service
        .load(CancellationToken::new())
        .await
        .err()
        .ok_or("hang unexpectedly loaded")?;
    let timeout_ms = start.elapsed().as_millis();
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"scope":"real installed model, native child cancellation and60s hung-worker deadline; synthetic text only","modelId":args[3],"cancelDuringLoad":{"error":load_cancel.to_string(),"cancelToReturnMs":load_cancel_ms},"cancelDuringGeneration":{"error":generation_error.to_string(),"cancelToReturnMs":generation_cancel_ms},"oversizedRequest":{"error":overflow.to_string()},"hungLoad":{"error":timeout.to_string(),"totalMs":timeout_ms},"gateReleased":gate.active()?.is_none(),"finalSnapshot":service.snapshot()?})
        )?
    );
    Ok(())
}
