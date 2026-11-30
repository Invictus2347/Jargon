//! Unauthenticated public metadata probe. Never creates credentials or calls inference.
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let service = jargon_openrouter::OpenRouterService::new(
        jargon_openrouter::Profile {
            profile_id: "730e4ef5-0499-4d65-84ee-8427e2e08013".into(),
            revision: 1,
        },
        jargon_openrouter::OpenRouterProfile::openai_only(),
    )?;
    let status = service
        .check_route(jargon_sync::CancellationToken::new())
        .await?;
    let image = service
        .check_image_route(jargon_sync::CancellationToken::new())
        .await;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"scope":"public metadata only; no credential or inference; not provider acceptance","textRoute":status,"imageRoute":image.map(|status| serde_json::json!({"available": status.image_available})).unwrap_or_else(|error| serde_json::json!({"available": false, "error": error.code})),"snapshot":service.snapshot()?})
        )?
    );
    Ok(())
}
