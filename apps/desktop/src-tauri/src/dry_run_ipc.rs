//! Explicit development gate, independent of frontend build mode.
#[tauri::command]
pub fn dry_run_available() -> bool {
    cfg!(debug_assertions)
}
#[tauri::command]
pub fn dry_run_compile(payload: String) -> Result<crate::dry_run::DryRunReply, String> {
    if !cfg!(debug_assertions) {
        return Err("Compiler practice is available only in development builds.".into());
    }
    let input = jargon_domain::json_payload::decode_bounded(
        &payload,
        65536,
        "Practice input exceeds 64 KiB; shorten Original. Nothing was sent.",
        "Invalid compiler practice controls.",
    )?;
    crate::dry_run::run(input)
}
