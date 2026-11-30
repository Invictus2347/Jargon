//! Standalone signed updater process. No renderer IPC, network, model or user text.
use jargon_domain::update_recovery::*;
fn run() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "update-fixture-helper")]
    if arguments.len() == 4 && arguments[0] == "--fixture-root" && arguments[2] == "--transaction" {
        return fixture(&arguments[1], &arguments[3]);
    }
    let trust = production_update_trust();
    if !trust.helper_admitted || trust.keys.is_empty() {
        return Err(UpdateError::Unavailable);
    }
    let manual_recovery = arguments.len() == 2 && arguments[0] == "--recover";
    if !manual_recovery
        && (arguments.len() != 4
            || arguments[0] != "--transaction"
            || arguments[2] != "--parent-pid")
    {
        return Err(UpdateError::HelperRejected);
    }
    let token = &arguments[1];
    let parent_pid = if manual_recovery {
        0
    } else {
        arguments[3]
            .parse()
            .map_err(|_| UpdateError::HelperRejected)?
    };
    let data = native_app_data()?;
    let bundle = installed_bundle_from_helper()?;
    let layout = UpdateLayout::checked(
        data.join("updates"),
        bundle,
        data.join("vault/personal.db"),
        data.join("vault/history.sqlcipher"),
    )?;
    verify_packaged_helper(
        &recovery_helper_path(&layout),
        trust
            .developer_team_id
            .as_deref()
            .ok_or(UpdateError::Unavailable)?,
    )?;
    let _lease = HelperLease::acquire(&layout)?;
    if manual_recovery {
        return execute_manual_recovery(&layout, token, &trust, &MacAppVerifier, &MacRestart);
    }
    execute_helper_transaction(
        &layout,
        token,
        parent_pid,
        &trust,
        &MacAppVerifier,
        &MacRestart,
        !manual_recovery,
    )
}
fn main() {
    if let Err(error) = run() {
        eprintln!("Updater stopped: {error}");
        std::process::exit(1);
    }
}
/// Never included in a default/release build. Fixture mode only accepts a marked
/// private temporary directory and cannot target an installed application.
#[cfg(feature = "update-fixture-helper")]
fn fixture(root: &str, token: &str) -> Result<()> {
    use std::{
        fs,
        path::{Path, PathBuf},
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct FixtureTrust {
        public_key: [u8; 32],
    }
    let root = fs::canonicalize(root)?;
    let temp = fs::canonicalize(std::env::temp_dir())?;
    if !root.starts_with(&temp) || root == temp {
        return Err(UpdateError::UnsafePath);
    }
    private_directory(&root)?;
    let marker = fs::read_to_string(root.join(".jargon-update-fixture"))?;
    if uuid::Uuid::parse_str(marker.trim()).is_err() {
        return Err(UpdateError::UnsafePath);
    }
    let config: FixtureTrust = read_bounded_json(&root.join("fixture-trust.json"), 2048)?;
    let layout = UpdateLayout::checked(
        root.join("updates"),
        root.join("Jargon.app"),
        root.join("personal.db"),
        root.join("history.sqlcipher"),
    )?;
    let trust = UpdateTrust {
        keys: vec![ReleaseKey {
            id: "fixture".into(),
            ed25519: config.public_key,
            first_build: 2,
            last_build: 9,
            revoked: false,
        }],
        developer_team_id: Some("FIXTURE123".into()),
        channel: "stable".into(),
        helper_admitted: true,
    };
    struct Verifier;
    impl AppVerifier for Verifier {
        fn verify(&self, path: &Path, expected: &AppIdentity) -> Result<()> {
            if fs::read_to_string(path.join("build"))? == expected.build.to_string() {
                Ok(())
            } else {
                Err(UpdateError::Identity)
            }
        }
    }
    struct Restart(PathBuf);
    impl RestartAdapter for Restart {
        fn restart(&self, path: &Path, expected: &AppIdentity) -> Result<()> {
            Verifier.verify(path, expected)?;
            durable_file(
                &self.0.join("restart-observed.json"),
                &serde_json::to_vec(&expected.build).map_err(|_| UpdateError::Conflict)?,
            )
        }
    }
    let _lease = HelperLease::acquire(&layout)?;
    execute_helper_transaction(&layout, token, 0, &trust, &Verifier, &Restart(root), false)
}
