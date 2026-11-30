//! Fixed Codex app-server stdio adapter. Never invokes a shell or arbitrary command endpoint.
pub mod isolated_profile;
use crate::invocation_context::{
    hex, CodexAdmission, InvocationApproval, InvocationControl, InvocationError as Error,
    InvocationPhase as Phase, InvocationPlan,
};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
const MAX_LINE: usize = 128 * 1024;
const MAX_TOTAL: usize = 16 * 1024 * 1024;
// Legacy inherited-profile setup cannot establish whole-agent policy.
// Only discover_isolated plus a bound native profile admission supports dispatch.
fn reject_legacy_profile() -> Result<(), Error> {
    Err(Error::PolicyChanged)
}
const RUN_LIMIT: Duration = Duration::from_secs(120);
/// Open once, without following the leaf link or waiting on a FIFO/device.
/// Verify the opened handle rather than a racy preceding path stat.
fn open_regular(path: &Path, max: u64) -> Result<File, Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| Error::Unavailable)?;
        let metadata = file.metadata().map_err(|_| Error::Unavailable)?;
        if !metadata.is_file() || metadata.len() == 0 || metadata.len() > max {
            return Err(Error::InvalidPlan);
        }
        Ok(file)
    }
    #[cfg(not(unix))]
    {
        let _ = (path, max);
        Err(Error::Unavailable)
    }
}
fn file_hash(path: &Path, max: u64) -> Result<String, Error> {
    use sha2::{Digest, Sha256};
    let mut file = open_regular(path, max)?;
    let mut hash = Sha256::new();
    let mut buf = [0u8; 8192];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|_| Error::Unavailable)?;
        if n == 0 {
            break;
        }
        total = total.checked_add(n as u64).ok_or(Error::InvalidPlan)?;
        if total > max {
            return Err(Error::InvalidPlan);
        }
        hash.update(&buf[..n]);
    }
    if total == 0 {
        return Err(Error::InvalidPlan);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn revalidate_files(a: &CodexAdmission) -> Result<(), Error> {
    if std::fs::canonicalize(&a.project).map_err(|_| Error::Unavailable)? != a.project
        || std::fs::canonicalize(&a.skill_path).map_err(|_| Error::Unavailable)? != a.skill_path
        || !a.project.is_dir()
    {
        return Err(Error::StaleAuthority);
    }
    if file_hash(&a.executable, 512 * 1024 * 1024)? != a.executable_sha256
        || file_hash(&a.skill_path, 256 * 1024)? != a.skill_sha256
    {
        return Err(Error::CapabilityChanged);
    }
    Ok(())
}
/// Exact personal-account binding. API key, organizations and missing identities are unsupported.
pub fn personal_account_binding(value: &Value) -> Result<(String, String), Error> {
    let a = value.get("account").ok_or(Error::AccountChanged)?;
    if a["type"] != "chatgpt"
        || !matches!(
            a["planType"].as_str(),
            Some("free" | "go" | "plus" | "pro" | "prolite")
        )
    {
        return Err(Error::AccountChanged);
    }
    let email = a["email"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 254 && !s.chars().any(char::is_control))
        .ok_or(Error::AccountChanged)?;
    Ok((
        hex(serde_json::to_vec(value).map_err(|_| Error::Protocol)?),
        email.to_owned(),
    ))
}
/// Hash the exact documented skills/list entry selected by native registry setup.
pub fn skill_descriptor_binding(
    value: &Value,
    project: &Path,
    name: &str,
    path: &Path,
) -> Result<String, Error> {
    let data = value["data"]
        .as_array()
        .filter(|d| d.len() == 1)
        .ok_or(Error::CapabilityChanged)?;
    let row = &data[0];
    if row["cwd"].as_str() != project.to_str()
        || row["errors"].as_array().is_none_or(|e| !e.is_empty())
    {
        return Err(Error::CapabilityChanged);
    }
    let entries = row["skills"]
        .as_array()
        .filter(|s| s.len() <= 256)
        .ok_or(Error::CapabilityChanged)?;
    let matches: Vec<_> = entries
        .iter()
        .filter(|s| {
            s["name"] == name && s["path"].as_str() == path.to_str() && s["enabled"] == true
        })
        .collect();
    if matches.len() != 1 {
        return Err(Error::CapabilityChanged);
    }
    Ok(hex(
        serde_json::to_vec(matches[0]).map_err(|_| Error::Protocol)?
    ))
}
/// Metadata-only result from an explicitly enabled connection. It is not a Run grant.
pub struct CodexDiscovery {
    pub account_binding: String,
    pub account_label: String,
    pub skills: Value,
    pub verified_at: Instant,
    pub effective_config_sha256: String,
}
pub fn discover(
    executable: &Path,
    executable_sha256: &str,
    project: &Path,
    cancel: &AtomicBool,
) -> Result<CodexDiscovery, Error> {
    reject_legacy_profile()?;
    discover_isolated(
        executable,
        executable_sha256,
        &isolated_profile::IsolatedProfile::reopen(project)?,
        cancel,
    )
}
/// Metadata-only explicit setup for a native-owned isolated profile; never starts a turn/login.
pub fn discover_isolated(
    executable: &Path,
    executable_sha256: &str,
    profile: &isolated_profile::IsolatedProfile,
    cancel: &AtomicBool,
) -> Result<CodexDiscovery, Error> {
    let project = profile.home();
    if !executable.is_absolute()
        || !project.is_absolute()
        || std::fs::canonicalize(project).map_err(|_| Error::Unavailable)? != project
        || file_hash(executable, 512 * 1024 * 1024)? != executable_sha256
    {
        return Err(Error::StaleAuthority);
    }
    if cancel.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    let command = profile.command(executable)?;
    let mut t = Transport::command(command)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let initialized = t.rpc("initialize", initialize_params(), cancel, deadline)?;
    if !initialized["userAgent"]
        .as_str()
        .is_some_and(|s| s.len() < 512 && s.contains("0.153.4"))
    {
        return Err(Error::Unavailable);
    }
    t.send(json!({"method":"initialized","params":{}}))?;
    let effective_config_sha256 = check_profile(&mut t, profile, cancel, deadline)?;
    let account = t.rpc(
        "account/read",
        json!({"refreshToken":false}),
        cancel,
        deadline,
    )?;
    let (account_binding, account_label) = personal_account_binding(&account)?;
    let skills = t.rpc(
        "skills/list",
        json!({"cwds":[project],"forceReload":true}),
        cancel,
        deadline,
    )?;
    if skills["data"].as_array().is_none_or(|v| v.len() != 1)
        || skills["data"][0]["cwd"].as_str() != project.to_str()
        || skills["data"][0]["skills"]
            .as_array()
            .is_none_or(|v| v.len() > 256)
        || skills["data"][0]["errors"]
            .as_array()
            .is_none_or(|v| !v.is_empty())
    {
        return Err(Error::CapabilityChanged);
    }
    Ok(CodexDiscovery {
        account_binding,
        account_label,
        skills,
        verified_at: Instant::now(),
        effective_config_sha256,
    })
}
struct Transport {
    child: Child,
    writer: Option<mpsc::SyncSender<(Vec<u8>, mpsc::Sender<bool>)>>,
    reader: mpsc::Receiver<Result<Value, Error>>,
    threads: Vec<thread::JoinHandle<()>>,
    next_id: u64,
    invalidated: bool,
    queued: Vec<Value>,
}
impl Transport {
    fn spawn(a: &CodexAdmission) -> Result<Self, Error> {
        let profile = isolated_profile::IsolatedProfile::reopen(&a.isolated_home)?;
        if profile.config_hash() != a.isolated_config_sha256 {
            return Err(Error::PolicyChanged);
        }
        let command = profile.command(&a.executable)?;
        Self::command(command)
    }
    fn command(mut command: Command) -> Result<Self, Error> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| Error::Unavailable)?;
        let mut stdin = child.stdin.take().ok_or(Error::Transport)?;
        let mut stdout = child.stdout.take().ok_or(Error::Transport)?;
        let (tx, rx) = mpsc::sync_channel::<(Vec<u8>, mpsc::Sender<bool>)>(2);
        let writer = thread::spawn(move || {
            while let Ok((mut bytes, ack)) = rx.recv() {
                let ok = stdin.write_all(&bytes).and_then(|_| stdin.flush()).is_ok();
                bytes.fill(0);
                let _ = ack.send(ok);
                if !ok {
                    break;
                }
            }
        });
        let (events, reader) = mpsc::sync_channel(16);
        let read = thread::spawn(move || {
            let mut line = Vec::new();
            let mut block = [0u8; 4096];
            let mut total = 0;
            loop {
                let count = match stdout.read(&mut block) {
                    Ok(0) => {
                        let _ = events.send(Err(Error::Transport));
                        break;
                    }
                    Ok(n) => n,
                    Err(_) => {
                        let _ = events.send(Err(Error::Transport));
                        break;
                    }
                };
                total += count;
                if total > MAX_TOTAL {
                    let _ = events.send(Err(Error::Protocol));
                    break;
                }
                for byte in &block[..count] {
                    if *byte == b'\n' {
                        let value = serde_json::from_slice(&line).map_err(|_| Error::Protocol);
                        line.fill(0);
                        line.clear();
                        if events.send(value).is_err() {
                            return;
                        }
                    } else {
                        line.push(*byte);
                        if line.len() > MAX_LINE {
                            line.fill(0);
                            let _ = events.send(Err(Error::Protocol));
                            return;
                        }
                    }
                }
                block.fill(0);
            }
        });
        Ok(Self {
            child,
            writer: Some(tx),
            reader,
            threads: vec![writer, read],
            next_id: 1,
            invalidated: false,
            queued: Vec::new(),
        })
    }
    fn send(&mut self, value: Value) -> Result<(), Error> {
        let mut bytes = serde_json::to_vec(&value).map_err(|_| Error::Protocol)?;
        if bytes.len() > 64 * 1024 {
            return Err(Error::InvalidPlan);
        }
        bytes.push(b'\n');
        let (tx, rx) = mpsc::channel();
        self.writer
            .as_ref()
            .ok_or(Error::Transport)?
            .send((bytes, tx))
            .map_err(|_| Error::Transport)?;
        if rx.recv_timeout(Duration::from_secs(2)) != Ok(true) {
            return Err(Error::Transport);
        }
        Ok(())
    }
    fn receive(&mut self, deadline: Instant) -> Result<Option<Value>, Error> {
        if Instant::now() >= deadline {
            return Err(Error::Deadline);
        }
        match self.reader.recv_timeout(Duration::from_millis(25)) {
            Ok(Ok(value)) => Ok(Some(value)),
            Ok(Err(error)) => Err(error),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(_) => Err(Error::Transport),
        }
    }
    fn rpc(
        &mut self,
        method: &str,
        params: Value,
        cancel: &AtomicBool,
        deadline: Instant,
    ) -> Result<Value, Error> {
        let id = self.next_id;
        self.next_id += 1;
        // Recheck at the dispatch boundary after any caller metadata/hash work.
        if cancel.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(Error::Deadline);
        }
        self.send(json!({"id":id,"method":method,"params":params}))?;
        loop {
            if cancel.load(Ordering::Acquire) {
                return Err(Error::Cancelled);
            }
            let Some(value) = self.receive(deadline)? else {
                continue;
            };
            if value.get("id").is_some() && value.get("method").is_none() {
                if value["id"] != id {
                    return Err(Error::Protocol);
                }
                if value.get("error").is_some() {
                    return Err(Error::Protocol);
                }
                return value.get("result").cloned().ok_or(Error::Protocol);
            }
            if value.get("id").is_some() {
                self.send(json!({
                    "id": value["id"],
                    "error": {
                        "code": -32601,
                        "message": "Approval is unavailable before turn identity is established",
                    },
                }))?;
                return Err(Error::ApprovalDenied);
            }
            match value["method"].as_str() {
                Some("account/updated" | "skills/changed") => self.invalidated = true,
                Some("turn/completed") => {
                    if self.queued.len() >= 4 {
                        return Err(Error::Protocol);
                    }
                    self.queued.push(value)
                }
                _ => {}
            }
        }
    }
}
impl Drop for Transport {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // SAFETY: plain syscall on integers. The child leads its own process group
            // (`process_group(0)` at spawn), so the negated pid names that group. The child is
            // not reaped until `child.wait()` below, so its pid, and with it the group id, cannot
            // have been reused by an unrelated process when this signal is sent.
            unsafe {
                kill(-(self.child.id() as i32), 9);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.writer.take();
        let (_, replacement) = mpsc::channel();
        let old = std::mem::replace(&mut self.reader, replacement);
        drop(old);
        for worker in self.threads.drain(..) {
            let _ = worker.join();
        }
    }
}
fn check_profile(
    t: &mut Transport,
    profile: &isolated_profile::IsolatedProfile,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<String, Error> {
    let config = t.rpc(
        "config/read",
        json!({"cwd":profile.home(),"includeLayers":true}),
        cancel,
        deadline,
    )?;
    let binding = profile.bind_effective_config(&config)?;
    let inventory = t.rpc(
        "mcpServerStatus/list",
        json!({"limit":100}),
        cancel,
        deadline,
    )?;
    isolated_profile::IsolatedProfile::require_empty_mcp_inventory(&inventory)?;
    if cancel.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    Ok(binding)
}
fn setup(t: &mut Transport, a: &CodexAdmission, c: &InvocationControl) -> Result<(), Error> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let initialized = t.rpc("initialize", initialize_params(), &c.cancel, deadline)?;
    if !initialized["userAgent"]
        .as_str()
        .is_some_and(|s| s.len() < 512 && s.contains("0.153.4"))
    {
        return Err(Error::Unavailable);
    }
    t.send(json!({"method":"initialized","params":{}}))?;
    let profile = isolated_profile::IsolatedProfile::reopen(&a.isolated_home)?;
    if profile.config_hash() != a.isolated_config_sha256
        || check_profile(t, &profile, &c.cancel, deadline)? != a.effective_config_sha256
    {
        return Err(Error::PolicyChanged);
    }
    let account = t.rpc(
        "account/read",
        json!({"refreshToken":false}),
        &c.cancel,
        deadline,
    )?;
    if personal_account_binding(&account)?.0 != a.account_sha256 {
        return Err(Error::AccountChanged);
    }
    let skills = t.rpc(
        "skills/list",
        json!({"cwds":[a.isolated_home],"forceReload":true}),
        &c.cancel,
        deadline,
    )?;
    if skill_descriptor_binding(&skills, &a.isolated_home, &a.skill_name, &a.skill_path)?
        != a.descriptor_sha256
    {
        return Err(Error::CapabilityChanged);
    }
    t.invalidated = false;
    Ok(())
}
fn approve(
    t: &mut Transport,
    value: &Value,
    thread_id: &str,
    turn_id: &str,
    admission: &CodexAdmission,
    c: &InvocationControl,
    deadline: Instant,
) -> Result<bool, Error> {
    let _ = admission;
    let method = value["method"].as_str().ok_or(Error::Protocol)?;
    let params = &value["params"];
    let request_id = value["id"].clone();
    if !(request_id.is_string() || request_id.is_u64())
        || params["threadId"] != thread_id
        || params["turnId"] != turn_id
    {
        return Err(Error::Protocol);
    }
    if !matches!(
        method,
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
    ) {
        t.send(json!({
            "id": request_id,
            "error": {
                "code": -32601,
                "message": "Unsupported destination approval; no authority granted",
            },
        }))?;
        return Err(Error::ApprovalDenied);
    }
    let encoded = serde_json::to_string(&request_id).map_err(|_| Error::Protocol)?;
    let command = params["command"]
        .as_str()
        .unwrap_or("Destination requests a file change");
    let cwd = params["cwd"].as_str().unwrap_or("");
    let reason = params["reason"]
        .as_str()
        .unwrap_or("The destination requires explicit approval.");
    if command.len() > 8192 || cwd.len() > 4096 || reason.len() > 2048 {
        return Err(Error::Protocol);
    }
    // The pinned approval schema cannot prove that accepting preserves authority.
    // Missing optional fields are not permission evidence. This adapter only denies.
    let allowed = false;
    {
        let mut live = c.live.lock().map_err(|_| Error::Unavailable)?;
        if c.cancel.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        live.receipt.phase = Phase::AwaitingApproval;
        live.receipt.approval = Some(InvocationApproval {
            request_id: encoded.clone(),
            thread_id: thread_id.into(),
            turn_id: turn_id.into(),
            command: command.into(),
            cwd: cwd.into(),
            reason: reason.into(),
            can_approve: allowed,
        });
        live.receipt.notice = if allowed {
            "The destination requests one approval. Run did not approve this action."
        } else {
            "This action exceeds the read-only adapter. Deny it and continue in Codex if broader authority is intended."
        }
        .into();
    }
    let mut decision = false;
    loop {
        if c.cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
            break;
        }
        let chosen = {
            let mut live = c.live.lock().map_err(|_| Error::Unavailable)?;
            live.decision.take()
        };
        if let Some((id, yes)) = chosen {
            if id != encoded || yes && !allowed {
                return Err(Error::StaleAuthority);
            }
            decision = yes;
            break;
        }
        if let Some(event) = t.receive(deadline)? {
            match event["method"].as_str() {
                Some("account/updated" | "skills/changed" | "turn/completed") => {
                    c.cancel.store(true, Ordering::Release);
                    return Err(Error::StaleAuthority);
                }
                _ => {
                    if event.get("id").is_some() {
                        return Err(Error::Protocol);
                    }
                }
            }
        }
    }
    if c.cancel.load(Ordering::Acquire) || t.invalidated {
        return Err(Error::Cancelled);
    }
    // No accept response exists, including if authority changes during validation.
    t.send(json!({"id":request_id,"result":{"decision":"cancel"}}))?;
    c.update(
        Phase::Submitted,
        if decision {
            None
        } else {
            Some(Error::ApprovalDenied)
        },
        if decision {
            "One destination action approved; waiting for its receipt."
        } else {
            "Destination approval denied; cancellation is requested, not rollback."
        },
    );
    Ok(decision)
}
pub(crate) fn execute(plan: InvocationPlan, control: Arc<InvocationControl>) {
    let mut attempted = false;
    let result = (|| {
        if control.cancel.load(Ordering::Acquire) {
            return Err(Error::Cancelled);
        }
        let profile = isolated_profile::IsolatedProfile::reopen(&plan.admission.isolated_home)?;
        if profile.config_hash() != plan.admission.isolated_config_sha256
            || plan.admission.skill_path
                != profile
                    .home()
                    .join("skills")
                    .join(&plan.admission.skill_name)
                    .join("SKILL.md")
        {
            return Err(Error::PolicyChanged);
        }
        revalidate_files(&plan.admission)?;
        let mut t = Transport::spawn(&plan.admission)?;
        let result = drive(&mut t, &plan, &control, &mut attempted);
        if result.is_err() && attempted {
            let ids = control.live.lock().ok().and_then(|live| {
                Some((
                    live.receipt.thread_id.clone()?,
                    live.receipt.turn_id.clone()?,
                ))
            });
            if let Some((thread_id, turn_id)) = ids {
                let _ = t.send(json!({
                    "id": 999998,
                    "method": "turn/interrupt",
                    "params": {"threadId": thread_id, "turnId": turn_id},
                }));
            }
        }
        result
    })();
    if let Err(error) = result {
        let phase = if attempted {
            Phase::OutcomeUnknown
        } else if error == Error::Cancelled {
            Phase::CancelledBeforeDispatch
        } else {
            Phase::Failed
        };
        let notice = if attempted {
            "Dispatch may have occurred. Do not retry automatically; inspect the destination task."
        } else {
            "Nothing was submitted. Repair the destination and prepare a new reviewed plan."
        };
        control.update(phase, Some(error), notice);
    }
}
/// The app-server handshake both discovery and a run open with.
fn initialize_params() -> serde_json::Value {
    json!({
        "clientInfo": {"name": "jargon_desktop", "title": "Jargon", "version": "0.1.0"},
        "capabilities": {"experimentalApi": false},
    })
}
fn drive(
    t: &mut Transport,
    plan: &InvocationPlan,
    c: &InvocationControl,
    attempted: &mut bool,
) -> Result<(), Error> {
    let a = &plan.admission;
    setup(t, a, c)?;
    let deadline = Instant::now()
        + if cfg!(test) {
            Duration::from_secs(3)
        } else {
            RUN_LIMIT
        };
    let thread_id = verify_destination(t, a, c, deadline)?;
    // The one-use native grant was consumed before launch. No retry path exists after this point.
    *attempted = true;
    c.update(
        Phase::Submitted,
        None,
        "Submitting the single reviewed skill. Acceptance is not completion.",
    );
    {
        let mut live = c.live.lock().map_err(|_| Error::Unavailable)?;
        live.receipt.thread_id = Some(thread_id.clone());
    }
    let turn = json!({
        "threadId": thread_id,
        "cwd": a.isolated_home,
        "approvalPolicy": "untrusted",
        "approvalsReviewer": "user",
        "sandboxPolicy": {"type": "readOnly", "networkAccess": false},
        "input": [
            {"type": "skill", "name": a.skill_name, "path": a.skill_path},
            {"type": "text", "text": &*plan.request},
        ],
    });
    let response = t.rpc("turn/start", turn, &c.cancel, deadline)?;
    let turn_id = response["turn"]["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or(Error::Protocol)?
        .to_owned();
    {
        let mut live = c.live.lock().map_err(|_| Error::Unavailable)?;
        live.receipt.turn_id = Some(turn_id.clone());
        live.receipt.notice = "Codex accepted the turn; waiting for completion.".into();
    }
    if t.invalidated {
        return Err(Error::StaleAuthority);
    }
    await_turn(t, a, c, &thread_id, &turn_id, deadline)
}
/// Opens the thread and re-checks account, skill, profile and files against the admission.
/// Nothing has been submitted when this returns.
fn verify_destination(
    t: &mut Transport,
    a: &CodexAdmission,
    c: &InvocationControl,
    deadline: Instant,
) -> Result<String, Error> {
    let thread = json!({
        "cwd": a.isolated_home,
        "model": a.model,
        "modelProvider": a.model_provider,
        "ephemeral": true,
        "sandbox": "read-only",
        "approvalPolicy": "untrusted",
        "approvalsReviewer": "user",
    });
    let started = t.rpc("thread/start", thread, &c.cancel, deadline)?;
    if started["model"] != a.model
        || started["modelProvider"] != a.model_provider
        || started["cwd"].as_str() != a.isolated_home.to_str()
        || started["approvalPolicy"] != "untrusted"
        || started["approvalsReviewer"] != "user"
        || started["sandbox"] != json!({"type":"readOnly","networkAccess":false})
        || started["thread"]["ephemeral"] != true
        || started["thread"]["cliVersion"] != "0.153.4"
    {
        return Err(Error::PolicyChanged);
    }
    let thread_id = started["thread"]["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or(Error::Protocol)?
        .to_owned();
    let account = t.rpc(
        "account/read",
        json!({"refreshToken":false}),
        &c.cancel,
        deadline,
    )?;
    if personal_account_binding(&account)?.0 != a.account_sha256 {
        return Err(Error::AccountChanged);
    }
    let skills = t.rpc(
        "skills/list",
        json!({"cwds":[a.isolated_home],"forceReload":true}),
        &c.cancel,
        deadline,
    )?;
    if skill_descriptor_binding(&skills, &a.isolated_home, &a.skill_name, &a.skill_path)?
        != a.descriptor_sha256
    {
        return Err(Error::CapabilityChanged);
    }
    let profile = isolated_profile::IsolatedProfile::reopen(&a.isolated_home)?;
    if check_profile(t, &profile, &c.cancel, deadline)? != a.effective_config_sha256 {
        return Err(Error::PolicyChanged);
    }
    revalidate_files(a)?;
    if t.invalidated {
        return Err(Error::StaleAuthority);
    }
    if c.cancel.load(Ordering::Acquire) {
        return Err(Error::Cancelled);
    }
    if Instant::now() >= deadline {
        return Err(Error::Deadline);
    }
    Ok(thread_id)
}
/// Waits for the submitted turn, answering approvals and interrupting on cancel or deadline.
fn await_turn(
    t: &mut Transport,
    a: &CodexAdmission,
    c: &InvocationControl,
    thread_id: &str,
    turn_id: &str,
    deadline: Instant,
) -> Result<(), Error> {
    let mut interrupted = false;
    let mut approval_denied = false;
    let mut cancel_deadline = None;
    loop {
        if (c.cancel.load(Ordering::Acquire) || Instant::now() >= deadline) && !interrupted {
            t.send(json!({
                "id": 999999,
                "method": "turn/interrupt",
                "params": {"threadId": thread_id, "turnId": turn_id},
            }))?;
            interrupted = true;
            cancel_deadline = Some(Instant::now() + Duration::from_secs(2));
        }
        let limit = cancel_deadline.unwrap_or(deadline);
        let value = if let Some(v) = t.queued.pop() {
            Some(v)
        } else {
            t.receive(limit)?
        };
        let Some(value) = value else { continue };
        if value.get("id").is_some() && value.get("method").is_some() {
            if value["params"]["cwd"]
                .as_str()
                .is_some_and(|cwd| Some(cwd) != a.isolated_home.to_str())
            {
                return Err(Error::StaleAuthority);
            }
            if !approve(t, &value, thread_id, turn_id, a, c, limit)? {
                approval_denied = true;
                c.cancel.store(true, Ordering::Release);
            }
            continue;
        }
        match value["method"].as_str() {
            Some("account/updated" | "skills/changed") => {
                c.cancel.store(true, Ordering::Release);
                return Err(Error::StaleAuthority);
            }
            Some("turn/completed") => {
                if value["params"]["threadId"] != thread_id
                    || value["params"]["turn"]["id"] != turn_id
                {
                    return Err(Error::Protocol);
                }
                let phase = match value["params"]["turn"]["status"].as_str() {
                    Some("completed") if !approval_denied => Phase::Completed,
                    Some("interrupted") => Phase::Cancelled,
                    Some("failed") => Phase::Failed,
                    _ => return Err(Error::Protocol),
                };
                let output = turn_output(&value)?;
                {
                    let mut live = c.live.lock().map_err(|_| Error::Unavailable)?;
                    live.receipt.output = if output.is_empty() || c.cancel.load(Ordering::Acquire) {
                        None
                    } else {
                        Some(output)
                    };
                }
                let notice = if phase == Phase::Completed {
                    "Codex reports this turn completed. Returned content is untrusted; task correctness is not independently verified."
                } else {
                    "The destination reports the turn stopped. Already performed effects are not rolled back."
                };
                c.update(
                    phase,
                    approval_denied.then_some(Error::ApprovalDenied),
                    notice,
                );
                return Ok(());
            }
            _ => {}
        }
    }
}
/// The agent's messages in a completed turn, bounded to 16 KiB.
fn turn_output(value: &serde_json::Value) -> Result<String, Error> {
    let mut output = String::new();
    if let Some(items) = value["params"]["turn"]["items"].as_array() {
        for item in items {
            if item["type"] == "agentMessage" {
                if let Some(text) = item["text"].as_str() {
                    if output.len() + text.len() > 16384 {
                        return Err(Error::Protocol);
                    }
                    output.push_str(text);
                    output.push('\n');
                }
            }
        }
    }
    Ok(output)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dictation::DictationKey,
        invocation_context::{InvocationBroker, InvocationView},
    };
    fn key() -> DictationKey {
        DictationKey {
            session_id: "fixture-session".into(),
            generation: 1,
            revision_id: 1,
        }
    }
    fn make_plan(root: &Path) -> InvocationPlan {
        let provenance = root.to_owned();
        let profile = if root.join("isolated").exists() {
            isolated_profile::IsolatedProfile::reopen(&root.join("isolated"))
        } else {
            isolated_profile::IsolatedProfile::create(&root.join("isolated"))
        }
        .unwrap();
        let root = profile.home();
        std::fs::write(
            root.join("SKILL.md"),
            "Synthetic read-only fixture; not a real skill invocation.",
        )
        .unwrap();
        let account = json!({"account":{"type":"chatgpt","email":"fixture@example.invalid","planType":"plus"},"requiresOpenaiAuth":true});
        let descriptor = json!({"name":"fixture-review","path":root.join("SKILL.md"),"enabled":true,"description":"Synthetic read-only fixture","scope":"repo"});
        let admission = CodexAdmission {
            executable: "/usr/bin/python3".into(),
            executable_sha256: file_hash(Path::new("/usr/bin/python3"), 512 * 1024 * 1024).unwrap(),
            version: "0.153.4".into(),
            model: "fixture-model".into(),
            model_provider: "openai".into(),
            project: provenance,
            isolated_home: root.into(),
            isolated_config_sha256: profile.config_hash().into(),
            effective_config_sha256: profile
                .bind_effective_config(&isolated_profile::tests::effective())
                .unwrap(),
            skill_path: root.join("SKILL.md"),
            skill_name: "fixture-review".into(),
            skill_sha256: file_hash(&root.join("SKILL.md"), 256 * 1024).unwrap(),
            descriptor_sha256: hex(serde_json::to_vec(&descriptor).unwrap()),
            account_sha256: personal_account_binding(&account).unwrap().0,
            account_label: "fixture@example.invalid".into(),
            policy_revision: 1,
            capability_revision: 1,
            read_only_review_reference: "synthetic protocol fixture only".into(),
        };
        InvocationPlan::reviewed(key(), admission, "Review the synthetic fixture.".into()).unwrap()
    }
    fn fixture(mode: &str, decision: Option<bool>) -> InvocationView {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let plan = make_plan(&root);
        let plan_id = plan.id.clone();
        let mut broker = InvocationBroker::default();
        broker.prepare(plan).unwrap();
        let work = broker.begin_run(&key(), &plan_id, 1).unwrap();
        let control = work.control.clone();
        let mode_owned = mode.to_owned();
        let child_root = work.plan.admission.isolated_home.clone();
        let worker = thread::spawn(move || {
            let mut cmd = Command::new("/usr/bin/python3");
            cmd.args(["-u", "-c", include_str!("fixtures/codex_app_server.py")])
                .current_dir(&child_root)
                .env(
                    "JARGON_PROTOCOL_CONFIG",
                    serde_json::to_string(&isolated_profile::tests::effective()).unwrap(),
                )
                .env("JARGON_PROTOCOL_FIXTURE", mode_owned)
                .env("JARGON_PROTOCOL_TRACE", child_root.join("trace"));
            let mut t = Transport::command(cmd).unwrap();
            let mut attempted = false;
            let result = drive(&mut t, &work.plan, &work.control, &mut attempted);
            if let Err(error) = result {
                work.control.update(
                    if attempted {
                        Phase::OutcomeUnknown
                    } else {
                        Phase::Failed
                    },
                    Some(error),
                    "Synthetic protocol fixture result",
                );
            }
        });
        let wait = Instant::now() + Duration::from_secs(5);
        let mut decided = false;
        loop {
            let view = broker.view();
            let receipt = view.receipt.as_ref().unwrap();
            if receipt.phase == Phase::AwaitingApproval && !decided {
                decided = true;
                let approval = receipt.approval.as_ref().unwrap();
                if let Some(yes) = decision {
                    if yes && !approval.can_approve {
                        assert_eq!(
                            broker.decide(
                                &key(),
                                &receipt.operation_id,
                                &approval.request_id,
                                true
                            ),
                            Err(Error::StaleAuthority)
                        );
                        broker
                            .decide(&key(), &receipt.operation_id, &approval.request_id, false)
                            .unwrap();
                    } else {
                        broker
                            .decide(&key(), &receipt.operation_id, &approval.request_id, yes)
                            .unwrap();
                    }
                }
            }
            if mode == "cancel" && receipt.turn_id.is_some() {
                control.cancel();
            }
            if worker.is_finished() {
                break;
            }
            assert!(Instant::now() < wait, "Fixture hung");
            thread::sleep(Duration::from_millis(5));
        }
        worker.join().unwrap();
        let view = broker.view();
        let trace = std::fs::read_to_string(root.join("isolated/trace")).unwrap_or_default();
        assert!(trace.lines().count() <= 1);
        if mode.starts_with("policy_") {
            assert!(trace.is_empty(), "Policy failure dispatched a turn");
        }
        view
    }
    #[test]
    fn expired_or_cancelled_rpc_enqueues_no_outbound_bytes() {
        for cancelled in [false, true] {
            let mut transport = Transport::command(Command::new("/usr/bin/true")).unwrap();
            let (outbound, received) = mpsc::sync_channel(2);
            transport.writer = Some(outbound);
            let cancel = AtomicBool::new(cancelled);
            let deadline = if cancelled {
                Instant::now() + Duration::from_secs(1)
            } else {
                Instant::now()
            };
            assert_eq!(
                transport.rpc("turn/start", json!({}), &cancel, deadline),
                Err(if cancelled {
                    Error::Cancelled
                } else {
                    Error::Deadline
                })
            );
            assert!(matches!(
                received.try_recv(),
                Err(mpsc::TryRecvError::Empty)
            ));
        }
    }
    #[test]
    fn legacy_profile_is_unavailable_even_in_test_builds() {
        assert_eq!(reject_legacy_profile(), Err(Error::PolicyChanged));
        let cancel = AtomicBool::new(false);
        assert!(matches!(
            discover(Path::new("/not/executed"), "", Path::new("/"), &cancel),
            Err(Error::PolicyChanged)
        ));
    }
    #[test]
    fn real_child_protocol_completed_is_not_transport_ack() {
        let view = fixture("complete", None);
        let r = view.receipt.unwrap();
        assert_eq!(r.phase, Phase::Completed);
        assert_eq!(r.output.as_deref(), Some("PROTOCOL FIXTURE ONLY\n"));
    }
    #[test]
    fn isolated_policy_changes_prevent_model_dispatch() {
        for mode in [
            "policy_hook",
            "policy_origin",
            "policy_mcp",
            "policy_feature",
            "policy_change",
            "policy_writable",
        ] {
            assert_eq!(
                fixture(mode, None).receipt.unwrap().error,
                Some(Error::PolicyChanged),
                "{mode}"
            );
        }
    }
    #[test]
    fn lost_transport_after_dispatch_is_unknown_without_retry() {
        assert_eq!(
            fixture("lost", None).receipt.unwrap().phase,
            Phase::OutcomeUnknown
        );
    }
    #[test]
    fn changed_account_and_disabled_skill_prevent_turn() {
        assert_eq!(
            fixture("account_change", None).receipt.unwrap().error,
            Some(Error::AccountChanged)
        );
        assert_eq!(
            fixture("stale_skill", None).receipt.unwrap().error,
            Some(Error::CapabilityChanged)
        );
    }
    #[test]
    fn wrong_turn_or_oversized_message_never_completes() {
        for mode in ["wrong_turn", "oversized"] {
            assert_eq!(
                fixture(mode, None).receipt.unwrap().phase,
                Phase::OutcomeUnknown
            );
        }
    }
    #[test]
    fn pinned_approvals_are_deny_only() {
        assert_eq!(
            fixture("approval", Some(true)).receipt.unwrap().phase,
            Phase::Cancelled
        );
        assert_eq!(
            fixture("approval_denied", Some(false))
                .receipt
                .unwrap()
                .phase,
            Phase::Cancelled
        );
        assert_eq!(
            fixture("escalation", Some(true)).receipt.unwrap().phase,
            Phase::Cancelled
        );
    }
    #[test]
    fn cancellation_uses_interrupt_and_matching_receipt() {
        assert_eq!(
            fixture("cancel", None).receipt.unwrap().phase,
            Phase::Cancelled
        );
    }
    #[test]
    fn double_run_and_reprepared_grant_replay_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let plan = make_plan(&root);
        let id = plan.id.clone();
        let mut broker = InvocationBroker::default();
        broker.prepare(plan).unwrap();
        let _work = broker.begin_run(&key(), &id, 1).unwrap();
        assert!(matches!(
            broker.begin_run(&key(), &id, 1),
            Err(Error::AlreadyConsumed)
        ));
        assert!(matches!(
            broker.prepare(make_plan(&root)),
            Err(Error::AlreadyConsumed)
        ));
    }
    #[test]
    fn absent_or_organizational_account_identity_rejected() {
        for value in [
            json!({"account":{"type":"apiKey"}}),
            json!({"account":{"type":"chatgpt","email":null,"planType":"plus"}}),
            json!({"account":{"type":"chatgpt","email":"x","planType":"team"}}),
        ] {
            assert!(personal_account_binding(&value).is_err());
        }
    }
    #[test]
    fn cancelled_grant_never_launches_or_submits() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let plan = make_plan(&root);
        let id = plan.id.clone();
        let mut broker = InvocationBroker::default();
        broker.prepare(plan).unwrap();
        let work = broker.begin_run(&key(), &id, 1).unwrap();
        work.control.cancel();
        work.run();
        assert_eq!(
            broker.view().receipt.unwrap().phase,
            Phase::CancelledBeforeDispatch
        );
    }
    #[test]
    fn stale_native_policy_and_extra_activation_tokens_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let plan = make_plan(&root);
        let id = plan.id.clone();
        let admission = plan.admission.clone();
        let mut broker = InvocationBroker::default();
        broker.prepare(plan).unwrap();
        assert!(matches!(
            broker.begin_run(&key(), &id, 2),
            Err(Error::StaleAuthority)
        ));
        for text in ["use $another-skill", "attach @other", "/other-command"] {
            assert!(InvocationPlan::reviewed(key(), admission.clone(), text.into()).is_err());
        }
    }
    #[test]
    fn approval_decision_is_bound_to_exact_native_request() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let plan = make_plan(&root);
        let id = plan.id.clone();
        let mut broker = InvocationBroker::default();
        broker.prepare(plan).unwrap();
        let work = broker.begin_run(&key(), &id, 1).unwrap();
        let op = broker.view().receipt.unwrap().operation_id;
        {
            let mut live = work.control.live.lock().unwrap();
            live.receipt.phase = Phase::AwaitingApproval;
            live.receipt.approval = Some(InvocationApproval {
                request_id: "bound-request".into(),
                thread_id: "thread".into(),
                turn_id: "turn".into(),
                command: "read fixture".into(),
                cwd: root.display().to_string(),
                reason: "fixture".into(),
                can_approve: true,
            });
        }
        assert_eq!(
            broker.decide(&key(), &op, "wrong-request", true),
            Err(Error::StaleAuthority)
        );
        broker.decide(&key(), &op, "bound-request", true).unwrap();
        assert_eq!(
            broker.decide(&key(), &op, "bound-request", true),
            Err(Error::StaleAuthority)
        );
    }
}
