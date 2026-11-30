//! Fixed signed helper handshake, durable receipts and startup transaction lookup.
use super::*;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperReady {
    pub token: String,
    pub nonce: String,
    pub layout_digest: String,
    pub parent_pid: u32,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActiveTransaction {
    schema_version: u32,
    token: String,
}
pub fn record_active(layout: &UpdateLayout, token: &str) -> Result<()> {
    uuid::Uuid::parse_str(token).map_err(|_| UpdateError::UnsafePath)?;
    durable_file(
        &layout.state_root.join("active.json"),
        &serde_json::to_vec(&ActiveTransaction {
            schema_version: 1,
            token: token.into(),
        })
        .map_err(|_| UpdateError::Conflict)?,
    )
}
pub fn clear_active(layout: &UpdateLayout, token: &str) -> Result<()> {
    if active_token(layout)?.as_deref() != Some(token) {
        return Err(UpdateError::Conflict);
    }
    fs::remove_file(layout.state_root.join("active.json"))?;
    fs::File::open(&layout.state_root)?.sync_all()?;
    Ok(())
}
pub fn active_token(layout: &UpdateLayout) -> Result<Option<String>> {
    let path = layout.state_root.join("active.json");
    if !path.try_exists()? {
        return Ok(None);
    }
    let active: ActiveTransaction = read_bounded_json(&path, 1024)?;
    if active.schema_version != 1 || uuid::Uuid::parse_str(&active.token).is_err() {
        return Err(UpdateError::Conflict);
    }
    Ok(Some(active.token))
}
pub fn read_bounded_json<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> Result<T> {
    if regular(path)?.len() > limit {
        return Err(UpdateError::TooLarge);
    }
    let mut bytes = vec![];
    open_regular(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(UpdateError::TooLarge);
    }
    serde_json::from_slice(&bytes).map_err(|_| UpdateError::HelperRejected)
}
pub fn current_build() -> BuildCompatibility {
    BuildCompatibility {
        version: env!("CARGO_PKG_VERSION").into(),
        build: option_env!("JARGON_BUILD_NUMBER")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1),
        accepted_build_floor: option_env!("JARGON_ACCEPTED_BUILD_FLOOR")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        stores: StoreKind::ALL
            .iter()
            .map(|kind| StoreVersion {
                kind: *kind,
                schema_min: 2,
                schema_max: 2,
                active_schema: 2,
            })
            .collect(),
    }
}
/// Admission is compiled into a reviewed release, never populated from IPC/files/manifest.
pub fn production_update_trust() -> UpdateTrust {
    UpdateTrust::default()
}
pub fn helper_path(layout: &UpdateLayout) -> PathBuf {
    layout
        .installed_app
        .join("Contents/MacOS/jargon-update-helper")
}
/// Signed helper identity is checked separately from the app's identity.
pub fn verify_packaged_helper(path: &Path, team: &str) -> Result<()> {
    if !cfg!(target_os = "macos")
        || team.len() != 10
        || !team.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(UpdateError::Identity);
    }
    regular(path)?;
    let requirement=format!("anchor apple generic and identifier \"com.jargon.desktop.update-helper\" and certificate leaf[subject.OU] = \"{team}\" and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists");
    super::native::checked_tool(
        "/usr/bin/codesign",
        &[
            "--verify".as_ref(),
            "--strict".as_ref(),
            "-R".as_ref(),
            requirement.as_ref(),
            path.as_os_str(),
        ],
    )?;
    Ok(())
}
pub struct HelperChild {
    child: Child,
}
impl Drop for HelperChild {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
impl HelperChild {
    /// No trust or executable path comes from the renderer. Parent retains ownership
    /// until it has received Ready; dropping the child aborts an uncommitted handoff.
    pub fn spawn(
        layout: &UpdateLayout,
        request: &HelperRequest,
        trust: &UpdateTrust,
        parent_pid: u32,
    ) -> Result<Self> {
        if !trust.helper_admitted {
            return Err(UpdateError::Unavailable);
        }
        let team = trust
            .developer_team_id
            .as_deref()
            .ok_or(UpdateError::Unavailable)?;
        let executable = prepare_recovery_helper(layout, team)?;
        let directory = layout.state_root.join(&request.token);
        private_directory(&directory)?;
        durable_file(
            &directory.join("request.json"),
            &serde_json::to_vec(request).map_err(|_| UpdateError::HelperRejected)?,
        )?;
        let child = Command::new(executable)
            .args([
                "--transaction",
                &request.token,
                "--parent-pid",
                &parent_pid.to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }
    pub fn wait_ready(
        &mut self,
        layout: &UpdateLayout,
        request: &HelperRequest,
        parent_pid: u32,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let path = layout.state_root.join(&request.token).join("ready.json");
        let start = Instant::now();
        loop {
            check_cancel(cancel)?;
            if path.exists() {
                let ready: HelperReady = read_bounded_json(&path, 2048)?;
                if ready.token == request.token
                    && ready.nonce == request.nonce
                    && ready.layout_digest == layout.digest()
                    && ready.parent_pid == parent_pid
                {
                    return Ok(());
                }
            }
            if self.child.try_wait()?.is_some() {
                return Err(UpdateError::HelperRejected);
            }
            if start.elapsed() > Duration::from_secs(10) {
                return Err(UpdateError::HelperRejected);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    pub fn wait_receipt(
        &mut self,
        layout: &UpdateLayout,
        request: &HelperRequest,
    ) -> Result<HelperReceipt> {
        let path = layout.state_root.join(&request.token).join("receipt.json");
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait()? {
                if !status.success() {
                    return Err(UpdateError::HelperRejected);
                }
                return read_bounded_json(&path, 4096);
            }
            if start.elapsed() > Duration::from_secs(45) {
                return Err(UpdateError::HelperRejected);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
fn parent_exists(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return true;
    }
    // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
    let result = unsafe { libc::kill(pid as i32, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}
pub fn execute_helper_transaction(
    layout: &UpdateLayout,
    token: &str,
    parent_pid: u32,
    trust: &UpdateTrust,
    verifier: &dyn AppVerifier,
    restart: &dyn RestartAdapter,
    wait_for_parent: bool,
) -> Result<()> {
    execute_with_lease(
        layout,
        token,
        trust,
        verifier,
        restart,
        (parent_pid, wait_for_parent, None),
    )
}
pub fn execute_manual_recovery(
    layout: &UpdateLayout,
    token: &str,
    trust: &UpdateTrust,
    verifier: &dyn AppVerifier,
    restart: &dyn RestartAdapter,
) -> Result<()> {
    let lease = StoreProcessLease::acquire(layout)?;
    let mut transaction = UpdateTransaction::load(layout, token)?;
    transaction.verify_release(trust)?;
    let request = transaction.handoff(HelperOperation::Recover, trust)?;
    durable_file(
        &transaction.directory().join("request.json"),
        &serde_json::to_vec(&request).map_err(|_| UpdateError::HelperRejected)?,
    )?;
    execute_with_lease(
        layout,
        token,
        trust,
        verifier,
        restart,
        (0, false, Some(lease)),
    )
}
fn execute_with_lease(
    layout: &UpdateLayout,
    token: &str,
    trust: &UpdateTrust,
    verifier: &dyn AppVerifier,
    restart: &dyn RestartAdapter,
    ownership: (u32, bool, Option<StoreProcessLease>),
) -> Result<()> {
    let (parent_pid, wait_for_parent, existing_lease) = ownership;
    let mut transaction = UpdateTransaction::load(layout, token)?;
    transaction.verify_release(trust)?;
    let request: HelperRequest =
        read_bounded_json(&transaction.directory().join("request.json"), 4096)?;
    if request.token != token
        || request.layout_digest != layout.digest()
        || transaction.journal.helper_nonce.as_deref() != Some(&request.nonce)
        || !trust.helper_admitted
    {
        return Err(UpdateError::HelperRejected);
    }
    if wait_for_parent && (parent_pid == 0 || parent_pid == std::process::id()) {
        return Err(UpdateError::HelperRejected);
    }
    durable_file(
        &transaction.directory().join("ready.json"),
        &serde_json::to_vec(&HelperReady {
            token: token.into(),
            nonce: request.nonce.clone(),
            layout_digest: layout.digest(),
            parent_pid,
        })
        .map_err(|_| UpdateError::HelperRejected)?,
    )?;
    if wait_for_parent {
        let start = Instant::now();
        while parent_exists(parent_pid) {
            if start.elapsed() > Duration::from_secs(30) {
                return Err(UpdateError::HelperRejected);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let stores = match existing_lease {
        Some(lease) => lease,
        None => StoreProcessLease::acquire(layout)?,
    };
    let receipt = transaction.run_helper(
        layout,
        &request,
        trust,
        &AtomicBool::new(false),
        verifier,
        &|_| Ok(()),
    )?;
    durable_file(
        &transaction.directory().join("receipt.json"),
        &serde_json::to_vec(&receipt).map_err(|_| UpdateError::HelperRejected)?,
    )?;
    // Release closed-store ownership before launching the new process.
    drop(stores);
    if request.operation == HelperOperation::Apply {
        transaction.restart_after_apply(layout, verifier, restart)?;
    } else {
        let previous = &transaction.journal.previous;
        let identity = AppIdentity {
            bundle_id: BUNDLE_ID.into(),
            version: previous.version.clone(),
            build: previous.build,
            developer_team_id: transaction.journal.manifest.developer_team_id.clone(),
            notarized: true,
        };
        verifier.verify(&layout.installed_app, &identity)?;
        restart.restart(&layout.installed_app, &identity)?;
    }
    Ok(())
}
pub struct MacRestart;
impl RestartAdapter for MacRestart {
    fn restart(&self, path: &Path, expected: &AppIdentity) -> Result<()> {
        MacAppVerifier.verify(path, expected)?;
        super::native::checked_tool("/usr/bin/open", &["-n".as_ref(), path.as_os_str()])?;
        Ok(())
    }
}
/// Fixed user app-data location independently reconstructed in the helper.
#[cfg(target_os = "macos")]
pub fn native_app_data() -> Result<PathBuf> {
    let mut storage = vec![0u8; 16384];
    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = std::ptr::null_mut();
    // SAFETY: `pwd`, `storage` and `result` are live, writable and correctly sized for the call.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            pwd.as_mut_ptr(),
            storage.as_mut_ptr().cast(),
            storage.len(),
            &mut result,
        )
    };
    if status != 0 || result.is_null() {
        return Err(UpdateError::UnsafePath);
    }
    // SAFETY: on success `result` points at the initialised `pwd`.
    let directory = unsafe { (*result).pw_dir };
    if directory.is_null() {
        return Err(UpdateError::UnsafePath);
    }
    // SAFETY: `directory` is non-null and is a NUL-terminated string inside `storage`, which is
    // still alive.
    let home = unsafe { std::ffi::CStr::from_ptr(directory) }
        .to_str()
        .map_err(|_| UpdateError::UnsafePath)?;
    Ok(PathBuf::from(home).join("Library/Application Support/com.jargon.desktop"))
}
#[cfg(not(target_os = "macos"))]
pub fn native_app_data() -> Result<PathBuf> {
    Err(UpdateError::Unavailable)
}
pub fn installed_bundle_from_helper() -> Result<PathBuf> {
    let executable = fs::canonicalize(std::env::current_exe()?)?;
    let root = native_app_data()?.join("updates");
    private_directory(&root)?;
    if executable != root.join("helper/jargon-update-helper") {
        return Err(UpdateError::UnsafePath);
    }
    let choice: NativeInstallation = read_bounded_json(&root.join("installation.json"), 128)?;
    installation_path(choice)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NativeInstallation {
    System,
    User,
}
fn installation_path(choice: NativeInstallation) -> Result<PathBuf> {
    match choice {
        NativeInstallation::System => Ok(PathBuf::from("/Applications/Jargon.app")),
        NativeInstallation::User => {
            let data = native_app_data()?;
            let home = data.ancestors().nth(3).ok_or(UpdateError::UnsafePath)?;
            Ok(home.join("Applications/Jargon.app"))
        }
    }
}
pub fn admit_installation(layout: &UpdateLayout) -> Result<()> {
    let choice = if layout.installed_app == installation_path(NativeInstallation::System)? {
        NativeInstallation::System
    } else if layout.installed_app == installation_path(NativeInstallation::User)? {
        NativeInstallation::User
    } else {
        return Err(UpdateError::Unavailable);
    };
    durable_file(
        &layout.state_root.join("installation.json"),
        &serde_json::to_vec(&choice).map_err(|_| UpdateError::UnsafePath)?,
    )
}
pub fn recovery_helper_path(layout: &UpdateLayout) -> PathBuf {
    layout.state_root.join("helper/jargon-update-helper")
}
fn prepare_recovery_helper(layout: &UpdateLayout, team: &str) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    admit_installation(layout)?;
    let source = helper_path(layout);
    verify_packaged_helper(&source, team)?;
    let directory = layout.state_root.join("helper");
    if !directory.exists() {
        new_directory(&directory)?;
    }
    private_directory(&directory)?;
    let target = recovery_helper_path(layout);
    let temporary = directory.join(format!(".helper-{}", uuid::Uuid::new_v4()));
    let outcome = (|| {
        copy_file(
            &source,
            &temporary,
            64 * 1024 * 1024,
            &AtomicBool::new(false),
        )?;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o700))?;
        verify_packaged_helper(&temporary, team)?;
        fs::File::open(&temporary)?.sync_all()?;
        fs::rename(&temporary, &target)?;
        fs::File::open(&directory)?.sync_all()?;
        Ok(target)
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    outcome
}

/// Process-wide transaction exclusion held across handoff creation and mutation.
pub struct HelperLease(fs::File);
impl HelperLease {
    pub fn acquire(layout: &UpdateLayout) -> Result<Self> {
        Self::acquire_named(layout, "helper.lock")
    }
    fn acquire_named(layout: &UpdateLayout, name: &str) -> Result<Self> {
        Self::acquire_root(&layout.state_root, name)
    }
    fn acquire_root(root: &Path, name: &str) -> Result<Self> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        private_directory(root)?;
        let path = root.join(name);
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)?;
        regular(&path)?;
        // SAFETY: `file` is open, so its fd is valid for the call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(UpdateError::Conflict);
        }
        Ok(Self(file))
    }
}
impl Drop for HelperLease {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: the lease still owns the open file, so its fd is valid.
        unsafe {
            libc::flock(self.0.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// Root holds this for the entire application lifetime, before opening stores.
/// The helper acquires it only after the parent exits, also excluding manual recovery.
pub struct StoreProcessLease {
    _lease: HelperLease,
}
impl StoreProcessLease {
    pub fn acquire_root(root: &Path) -> Result<Self> {
        Ok(Self {
            _lease: HelperLease::acquire_root(root, "stores.lock")?,
        })
    }
    pub fn acquire(layout: &UpdateLayout) -> Result<Self> {
        Ok(Self {
            _lease: HelperLease::acquire_named(layout, "stores.lock")?,
        })
    }
}
