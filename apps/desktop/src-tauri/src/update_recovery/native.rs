//! Fixed local macOS verification tools. Never executes code from the release manifest.
use super::*;
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub(super) fn checked_tool(tool: &str, arguments: &[&std::ffi::OsStr]) -> Result<String> {
    let mut child = Command::new(tool)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| UpdateError::Identity)?;
    let stdout = child.stdout.take().ok_or(UpdateError::Identity)?;
    let reader = std::thread::spawn(move || {
        let mut bytes = vec![];
        stdout.take(4097).read_to_end(&mut bytes).map(|_| bytes)
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err(UpdateError::Identity);
            }
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| UpdateError::Identity)?
        .map_err(|_| UpdateError::Identity)?;
    if !status.success() || bytes.len() > 4096 {
        return Err(UpdateError::Identity);
    }
    String::from_utf8(bytes)
        .map(|v| v.trim().to_string())
        .map_err(|_| UpdateError::Identity)
}
pub struct MacAppVerifier;
impl AppVerifier for MacAppVerifier {
    fn verify(&self, path: &Path, expected: &AppIdentity) -> Result<()> {
        if !cfg!(target_os = "macos")
            || expected.bundle_id != BUNDLE_ID
            || !expected.notarized
            || expected.developer_team_id.len() != 10
            || !expected
                .developer_team_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric())
        {
            return Err(UpdateError::Identity);
        }
        let requirement=format!("anchor apple generic and identifier \"{}\" and certificate leaf[subject.OU] = \"{}\" and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists",BUNDLE_ID,expected.developer_team_id);
        checked_tool(
            "/usr/bin/codesign",
            &[
                "--verify".as_ref(),
                "--deep".as_ref(),
                "--strict".as_ref(),
                "--all-architectures".as_ref(),
                "-R".as_ref(),
                requirement.as_ref(),
                path.as_os_str(),
            ],
        )?;
        checked_tool(
            "/usr/sbin/spctl",
            &[
                "--assess".as_ref(),
                "--type".as_ref(),
                "execute".as_ref(),
                path.as_os_str(),
            ],
        )?;
        let plist = path.join("Contents/Info.plist");
        regular(&plist)?;
        for (key, value) in [
            ("CFBundleIdentifier", expected.bundle_id.clone()),
            ("CFBundleShortVersionString", expected.version.clone()),
            ("CFBundleVersion", expected.build.to_string()),
        ] {
            if checked_tool(
                "/usr/bin/plutil",
                &[
                    "-extract".as_ref(),
                    key.as_ref(),
                    "raw".as_ref(),
                    "-o".as_ref(),
                    "-".as_ref(),
                    plist.as_os_str(),
                ],
            )? != value
            {
                return Err(UpdateError::Identity);
            }
        }
        Ok(())
    }
}
/// Packaged signed helper implements this seam only after fixed helper identity admission.
/// An implementation must reverify its launch target and return launch acceptance, never health.
pub trait RestartAdapter {
    fn restart(&self, path: &Path, expected: &AppIdentity) -> Result<()>;
}
impl UpdateTransaction {
    pub fn restart_after_apply(
        &self,
        layout: &UpdateLayout,
        verifier: &dyn AppVerifier,
        restart: &dyn RestartAdapter,
    ) -> Result<()> {
        if self.journal.phase != UpdatePhase::AwaitingHealth {
            return Err(UpdateError::Conflict);
        }
        let m = &self.journal.manifest;
        let identity = AppIdentity {
            bundle_id: m.bundle_id.clone(),
            version: m.version.clone(),
            build: m.build,
            developer_team_id: m.developer_team_id.clone(),
            notarized: true,
        };
        verifier.verify(&layout.installed_app, &identity)?;
        if tree_hash(
            &layout.installed_app,
            &std::sync::atomic::AtomicBool::new(false),
        )? != self.journal.candidate_app_digest
        {
            return Err(UpdateError::HashMismatch);
        }
        restart.restart(&layout.installed_app, &identity)
    }
}
