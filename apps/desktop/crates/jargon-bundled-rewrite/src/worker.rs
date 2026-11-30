use crate::{catalog, Error, Result};
use serde::{Deserialize, Serialize};
use std::os::unix::{
    fs::{MetadataExt, PermissionsExt},
    process::CommandExt,
};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};
const FLAG: &str = "--jargon-bundled-rewrite-worker";
pub const MAX_COMBINED_BYTES: u64 = 10 * 1024 * 1024 * 1024;
// kern.memorystatus_vm_pressure_level: 1 normal, 2 warning, 4 critical.
// Warning is routine on a busy Mac with plenty free, so only critical refuses.
pub const CRITICAL_PRESSURE: u32 = 4;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Launch {
    pub model_id: String,
    pub model_root: PathBuf,
    pub socket: PathBuf,
}
#[derive(Serialize, Deserialize)]
struct Hello {
    schema_version: u32,
    pid: u32,
}
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceReceipt {
    pub peak_resident_bytes: u64,
    pub peak_physical_bytes: u64,
    pub last_pressure_level: Option<u32>,
    pub ip_egress_policy: String,
    pub sandboxed_runtime_ready: bool,
}
pub fn is_worker_invocation() -> bool {
    std::env::args_os().nth(1).is_some_and(|a| a == FLAG)
}
fn write_frame(output: &mut impl Write, body: &[u8]) -> Result<()> {
    if body.len() > 8192 {
        return Err(Error::Integrity);
    }
    output.write_all(&(body.len() as u32).to_le_bytes())?;
    output.write_all(body)?;
    output.flush()?;
    Ok(())
}
fn read_frame(input: &mut impl Read) -> Result<Vec<u8>> {
    let mut size = [0; 4];
    input.read_exact(&mut size)?;
    let n = u32::from_le_bytes(size) as usize;
    if n > 8192 {
        return Err(Error::Integrity);
    }
    let mut b = vec![0; n];
    input.read_exact(&mut b)?;
    Ok(b)
}
#[cfg(target_os = "macos")]
fn usage(pid: u32) -> Result<(u64, u64)> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` is a zeroed `rusage_info_v4`, the exact struct `RUSAGE_INFO_V4` asks the
    // kernel to fill, and it outlives the call.
    let rc = unsafe {
        libc::proc_pid_rusage(pid as i32, libc::RUSAGE_INFO_V4, info.as_mut_ptr().cast())
    };
    if rc != 0 {
        return Err(Error::MemoryMonitorUnavailable);
    }
    // SAFETY: the struct was zero-initialized (a valid value for these plain integers) and the
    // call succeeded, so it holds the kernel's report.
    let info = unsafe { info.assume_init() };
    Ok((info.ri_resident_size, info.ri_phys_footprint))
}
#[cfg(not(target_os = "macos"))]
fn usage(_: u32) -> Result<(u64, u64)> {
    Err(Error::UnsupportedPlatform)
}
#[cfg(target_os = "macos")]
pub(crate) fn pressure() -> Result<u32> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>();
    // SAFETY: the name is a NUL-terminated literal; `value` and `size` describe one writable
    // `u32` that outlives the call; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&mut value as *mut u32).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && size == 4 {
        Ok(value)
    } else {
        Err(Error::MemoryMonitorUnavailable)
    }
}
#[cfg(not(target_os = "macos"))]
pub(crate) fn pressure() -> Result<u32> {
    Err(Error::UnsupportedPlatform)
}
struct Process {
    child: Mutex<Child>,
    stopped: AtomicBool,
}
fn stop(child: &Arc<Process>) -> bool {
    if child.stopped.swap(true, Ordering::AcqRel) {
        return false;
    }
    if let Ok(mut c) = child.child.lock() {
        let pid = c.id();
        // SAFETY: plain syscall with no pointers. The worker was spawned with
        // `process_group(0)`, so `-pid` names its own group, and holding the child lock before
        // the single reap below keeps that pid from being reused meanwhile.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        };
        let _ = c.wait();
    }
    true
}
fn exited_without_reaping(process: &Process) -> Result<bool> {
    if process.stopped.load(Ordering::Acquire) {
        return Ok(true);
    }
    let child = process.child.lock().map_err(|_| Error::State)?;
    let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    // Keep an exited supervisor waitable until stop() kills its owned group.
    // Its PID cannot be reused before the single final wait/reap.
    // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call; `WNOWAIT` leaves the
    // child waitable, so ownership of its reap is unchanged.
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id(),
            info.as_mut_ptr(),
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if rc != 0 {
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
            process.stopped.store(true, Ordering::Release);
        }
        return Err(Error::ChildCrashed);
    }
    // SAFETY: zero-initialized and, on success, filled by `waitid`; with `WNOHANG` a still
    // running child leaves `si_pid` zero, which is what is tested.
    Ok(unsafe { info.assume_init().si_pid() } != 0)
}
pub(crate) fn resource_admission(pressure: u32, resident: u64, physical: u64) -> Result<()> {
    if pressure >= CRITICAL_PRESSURE || resident.max(physical) > MAX_COMBINED_BYTES {
        Err(Error::MemoryPressure)
    } else {
        Ok(())
    }
}
struct ServerChild(Child);
impl Drop for ServerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Owns a supervisor process group and the inherited lifetime pipe. Drop kills and reaps.
pub(crate) struct ManagedChild {
    child: Arc<Process>,
    _input: ChildStdin,
    hello: Mutex<mpsc::Receiver<Result<Hello>>>,
    pid: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    reason: Arc<AtomicU8>,
    resources: Arc<Mutex<ResourceReceipt>>,
    monitor: Option<thread::JoinHandle<()>>,
}
impl ManagedChild {
    pub fn spawn(executable: &Path, launch: &Launch) -> Result<Self> {
        let mut c = Command::new(executable)
            .arg(FLAG)
            .arg(std::process::id().to_string())
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        let mut input = c.stdin.take().ok_or(Error::ChildCrashed)?;
        let mut output = c.stdout.take().ok_or(Error::ChildCrashed)?;
        let child = Arc::new(Process {
            child: Mutex::new(c),
            stopped: AtomicBool::new(false),
        });
        if let Err(error) = write_frame(
            &mut input,
            &serde_json::to_vec(launch).map_err(|_| Error::State)?,
        ) {
            stop(&child);
            return Err(error);
        }
        let (tx, hello) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let parsed = read_frame(&mut output)
                .and_then(|body| serde_json::from_slice(&body).map_err(|_| Error::ChildCrashed));
            let _ = tx.send(parsed);
        });
        let pid = Arc::new(AtomicU32::new(0));
        let stopping = Arc::new(AtomicBool::new(false));
        let reason = Arc::new(AtomicU8::new(0));
        let resources = Arc::new(Mutex::new(ResourceReceipt {
            ip_egress_policy: "deny_ip_allow_owned_unix_socket".into(),
            ..Default::default()
        }));
        let (ch, sp, st, why, stats) = (
            child.clone(),
            pid.clone(),
            stopping.clone(),
            reason.clone(),
            resources.clone(),
        );
        let monitor = thread::spawn(move || {
            while !st.load(Ordering::Acquire) {
                let server = sp.load(Ordering::Acquire);
                if server > 0 {
                    let parent = usage(std::process::id());
                    let supervisor = ch
                        .child
                        .lock()
                        .ok()
                        .map(|x| x.id())
                        .ok_or(Error::State)
                        .and_then(usage);
                    let server_usage = usage(server);
                    let p = pressure();
                    if let (Ok((a, b)), Ok((c, d)), Ok((e, f)), Ok(pressure)) =
                        (parent, supervisor, server_usage, p)
                    {
                        let rss = a + c + e;
                        let footprint = b + d + f;
                        if let Ok(mut r) = stats.lock() {
                            r.peak_resident_bytes = r.peak_resident_bytes.max(rss);
                            r.peak_physical_bytes = r.peak_physical_bytes.max(footprint);
                            r.last_pressure_level = Some(pressure);
                        }
                        if resource_admission(pressure, rss, footprint).is_err() {
                            why.store(1, Ordering::Release);
                            stop(&ch);
                            break;
                        }
                    } else {
                        why.store(2, Ordering::Release);
                        stop(&ch);
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        Ok(Self {
            child,
            _input: input,
            hello: Mutex::new(hello),
            pid,
            stop: stopping,
            reason,
            resources,
            monitor: Some(monitor),
        })
    }
    pub fn poll(&self) -> Result<bool> {
        if self.reason.load(Ordering::Acquire) == 1 {
            return Err(Error::MemoryPressure);
        }
        if self.reason.load(Ordering::Acquire) == 2 {
            return Err(Error::MemoryMonitorUnavailable);
        }
        if exited_without_reaping(&self.child)? {
            return Err(Error::ChildCrashed);
        }
        if self.pid.load(Ordering::Acquire) > 0 {
            return Ok(true);
        }
        match self.hello.lock().map_err(|_| Error::State)?.try_recv() {
            Ok(Ok(h)) if h.schema_version == 1 && h.pid > 1 => {
                self.pid.store(h.pid, Ordering::Release);
                Ok(true)
            }
            Ok(_) | Err(mpsc::TryRecvError::Disconnected) => Err(Error::ChildCrashed),
            Err(mpsc::TryRecvError::Empty) => Ok(false),
        }
    }
    pub fn mark_ready(&self) {
        if let Ok(mut r) = self.resources.lock() {
            r.sandboxed_runtime_ready = true;
        }
    }
    pub fn resources(&self) -> ResourceReceipt {
        self.resources.lock().map(|r| r.clone()).unwrap_or_default()
    }
    pub fn kill(&self) {
        stop(&self.child);
    }
}
impl Drop for ManagedChild {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        stop(&self.child);
        if let Some(t) = self.monitor.take() {
            let _ = t.join();
        }
    }
}
pub(crate) fn sandbox_profile(path: &str) -> String {
    format!("(version 1)(allow default)(deny network*)(allow network-bind (local unix-socket (path-literal \"{path}\")))(allow network-inbound (local unix-socket (path-literal \"{path}\")))")
}
pub fn run_worker() -> Result<()> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err(Error::UnsupportedPlatform);
    }
    let parent = std::env::args()
        .nth(2)
        .and_then(|x| x.parse::<u32>().ok())
        .filter(|n| *n > 1)
        .ok_or(Error::Integrity)?;
    let mut input = std::io::stdin();
    let launch: Launch =
        serde_json::from_slice(&read_frame(&mut input)?).map_err(|_| Error::Integrity)?;
    let p = catalog::profile(&launch.model_id)?;
    crate::install::validate(&launch.model_root, p)?;
    let dir = launch.socket.parent().ok_or(Error::UnsafePath)?;
    let meta = fs::symlink_metadata(dir)?;
    if !launch.model_root.is_absolute()
        || !launch.socket.is_absolute()
        || !meta.is_dir()
        || meta.permissions().mode() & 0o777 != 0o700
        // SAFETY: `geteuid` takes no arguments and cannot fail.
        || meta.uid() != unsafe { libc::geteuid() }
        || fs::canonicalize(dir)? != dir
        || launch.socket.file_name().and_then(|x| x.to_str()) != Some("model.sock")
        || launch.socket.exists()
    {
        return Err(Error::UnsafePath);
    }
    let path = launch.socket.to_str().ok_or(Error::UnsafePath)?;
    if path.contains(['"', '\\', '\n', '\r']) {
        return Err(Error::UnsafePath);
    }
    let sandbox = sandbox_profile(path);
    let mut child = ServerChild(
        Command::new("/usr/bin/sandbox-exec")
            .arg("-p")
            .arg(sandbox)
            .arg(launch.model_root.join("runtime/llama-server"))
            .arg("-m")
            .arg(launch.model_root.join("model.gguf"))
            .args([
                "--alias",
                p.id,
                "--host",
                path,
                "--ctx-size",
                "8192",
                "--parallel",
                "1",
                "--jinja",
                "--no-context-shift",
                "--no-webui",
                "--no-warmup",
                "--log-disable",
                "--cors-origins",
                "",
            ])
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let pid = child.0.id();
    write_frame(
        &mut std::io::stdout(),
        &serde_json::to_vec(&Hello {
            schema_version: 1,
            pid,
        })
        .map_err(|_| Error::State)?,
    )?;
    let eof = Arc::new(AtomicBool::new(false));
    let flag = eof.clone();
    thread::spawn(move || {
        let mut b = [0];
        let _ = input.read(&mut b);
        flag.store(true, Ordering::Release);
    });
    loop {
        // SAFETY: `getppid` takes no arguments and cannot fail.
        if eof.load(Ordering::Acquire) || unsafe { libc::getppid() } as u32 != parent {
            let _ = child.0.kill();
            let _ = child.0.wait();
            return Ok(());
        }
        if child.0.try_wait()?.is_some() {
            return Err(Error::ChildCrashed);
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exited_supervisor_remains_waitable_until_single_group_stop() {
        let child = Command::new("/bin/sh")
            .args(["-c", "exit 9"])
            .process_group(0)
            .spawn()
            .unwrap();
        let process = Arc::new(Process {
            child: Mutex::new(child),
            stopped: AtomicBool::new(false),
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !exited_without_reaping(&process).unwrap() {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        // A second WNOWAIT observes the same child, proving poll did not reap its PID.
        assert!(exited_without_reaping(&process).unwrap());
        assert!(stop(&process));
        assert!(!stop(&process));
        assert_eq!(
            process.child.lock().unwrap().wait().unwrap().code(),
            Some(9)
        );
    }
    #[test]
    fn unavailable_memory_probe_kills_owned_child() {
        let dir = tempfile::tempdir_in("/private/tmp").unwrap();
        let launch = Launch {
            model_id: crate::SMALL_ID.into(),
            model_root: dir.path().into(),
            socket: dir.path().join("model.sock"),
        };
        let script = dir.path().join("sleep-worker");
        fs::write(&script, "#!/bin/sh\nexec /bin/sleep 60\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        let child = ManagedChild::spawn(&script, &launch).unwrap();
        child.pid.store(u32::MAX, Ordering::Release); // impossible PID forces actual probe failure
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !matches!(child.poll(), Err(Error::MemoryMonitorUnavailable)) {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(child.child.stopped.load(Ordering::Acquire));
        assert!(!stop(&child.child));
    }
}
