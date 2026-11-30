//! "Your own CLI" provider family: run a vendor's own, officially distributed
//! command-line tool non-interactively, the way the user already runs it.
//! Jargon never reads, copies or forwards a CLI's credential files; each binary
//! authenticates itself with its own login.
//!
//! Every tool is one row of `ADAPTERS`: program, print-mode arguments, model
//! flag, how the prompt is handed over, how the reply is read, how to ask
//! whether it is signed in, and whether it keeps a warm process (`warm`).
//! Design notes: docs/design/cli-providers.md.
mod warm;

use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    io::{Read, Write},
    os::fd::AsRawFd,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant, SystemTime},
};

const RUN_TIMEOUT: Duration = Duration::from_secs(RUN_TIMEOUT_SECS);
/// How long `await_warm` waits for a warm process after a tool is chosen.
const WARM_WAIT: Duration = Duration::from_secs(15);
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// How often a running CLI checks the caller's cancel flag. Its exit is noticed
/// at once: a thread blocks on `waitid`.
const CANCEL_POLL: Duration = Duration::from_millis(20);
/// How long output is still read once the CLI's process group is gone. Only a
/// process that left the group can hold a pipe open that long; the pipe is
/// then closed on it.
const ESCAPED_GRACE: Duration = Duration::from_millis(200);
const MAX_OUTPUT: usize = 1024 * 1024;
const MAX_PROMPT: usize = 256 * 1024;
/// Prompts handed over as an argument stay well inside macOS's 1 MB argv limit.
const MAX_ARG_PROMPT: usize = 100 * 1024;
const CLAUDE_SYSTEM: &str =
    "Follow the instructions in the user message exactly. Reply with only what they ask for.";
const NO_TOOLS_PREAMBLE: &str =
    "Do not run commands or use tools. Reply with only the requested text.\n\n";
/// Above this a hotkey feels slow; the Providers page says so.
pub const SLOW_MILLIS: u64 = 5_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    Claude,
    Codex,
    Grok,
    Antigravity,
    Gemini,
    Cursor,
    OpenCode,
    Copilot,
    Qwen,
    Kimi,
}

/// How the prompt reaches the tool.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prompt {
    /// Written to stdin; the print-mode arguments already select that.
    Stdin,
    /// Written to stdin and selected by a trailing `-` argument.
    StdinDash,
    /// The last argument, after this flag ("" for a positional prompt). Visible in
    /// `ps` while the call runs; only for tools with no documented stdin or file input.
    Arg(&'static str),
    /// A private (0600) file named after this flag, deleted when the call ends.
    File(&'static str),
}

/// How the final message is read back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reply {
    /// Claude Code `--output-format json`: `{"result": ..., "is_error": ...}`.
    Claude,
    /// One JSON object (or an array/JSONL of events) with `result` or `response`.
    Json,
    /// Plain text on stdout.
    Plain,
    /// A file named by `--output-last-message`.
    LastFile,
}

/// What stops the tool acting on the machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tools {
    /// No tools at all.
    Disabled,
    /// A documented read-only or plan mode.
    ReadOnly,
    /// Only the prompt asks it not to.
    NotEnforced,
}

impl Tools {
    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ReadOnly => "read-only",
            Self::NotEnforced => "not enforced",
        }
    }
}

/// A way to ask whether the tool is signed in without making a model call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Auth {
    /// The tool has no status command, so the first run reports it.
    Unknown,
    /// `auth status` printing `{"loggedIn": bool}`.
    ClaudeJson,
    /// These arguments exit 0 when signed in.
    ExitCode(&'static [&'static str]),
}

pub struct Adapter {
    /// Stable id used by the UI, the route marker and saved settings.
    pub id: &'static str,
    /// What the tool is called in plain text.
    pub name: &'static str,
    pub binary: &'static str,
    /// Native route number; 0 to 5 belong to other providers.
    pub route: u8,
    /// Print-mode and speed arguments, before the model and prompt.
    pub args: &'static [&'static str],
    pub model_flag: Option<&'static str>,
    pub prompt: Prompt,
    pub reply: Reply,
    pub auth: Auth,
    /// The command a person runs in Terminal to sign in.
    pub login: &'static str,
    pub tools: Tools,
    /// The arguments document that no transcript of the request is saved.
    pub no_transcript: bool,
    /// Keeps a warm streaming process; only where the CLI documents one.
    pub warm: bool,
    /// Measured above `SLOW_MILLIS` for a one-word reply: slow for hotkeys.
    pub slow: bool,
    /// Extra install folders under the home directory.
    pub extra_dirs: &'static [&'static str],
    /// `-c` style overrides added after `args`.
    pub overrides: fn() -> Vec<String>,
    /// Environment set for every run of the tool, probes included.
    pub env: &'static [(&'static str, &'static str)],
}

fn no_overrides() -> Vec<String> {
    Vec::new()
}

/// Codex still loads plugins, skills, MCP servers and feature tools that
/// `--ignore-user-config` does not cover (measured 22,802 input tokens and an
/// MCP sign-in attempt without these, 10,056 and none with them). The feature
/// list and content settings are the ones the isolated Codex profile vets.
fn codex_isolation() -> Vec<String> {
    use jargon_domain::invocation_codex::isolated_profile::{CONTENT_SETTINGS, FLAGS};
    FLAGS
        .iter()
        .map(|flag| format!("features.{flag}=false"))
        .chain(CONTENT_SETTINGS.iter().map(|setting| setting.to_string()))
        .chain(["mcp_servers={}".to_string()])
        .flat_map(|setting| ["-c".to_string(), setting])
        .collect()
}

const ADAPTERS: [Adapter; 10] = [
    Adapter {
        id: "claude",
        name: "Claude Code",
        binary: "claude",
        route: 6,
        args: &[
            "-p",
            "--output-format",
            "json",
            "--tools",
            "",
            "--system-prompt",
            CLAUDE_SYSTEM,
            "--no-session-persistence",
            "--disable-slash-commands",
            "--strict-mcp-config",
            // No user, project or local settings: their hooks and plugins would
            // run on every dictation. Sign-in is not a setting, so it still works.
            "--setting-sources",
            "",
        ],
        model_flag: Some("--model"),
        prompt: Prompt::Stdin,
        reply: Reply::Claude,
        auth: Auth::ClaudeJson,
        login: "claude",
        tools: Tools::Disabled,
        // --no-session-persistence.
        no_transcript: true,
        warm: true,
        slow: false,
        extra_dirs: &[".claude/local"],
        overrides: no_overrides,
        // No self-update mid-request, and no telemetry or other traffic a
        // rewrite does not need.
        env: &[
            ("DISABLE_AUTOUPDATER", "1"),
            ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
        ],
    },
    Adapter {
        id: "codex",
        name: "Codex",
        binary: "codex",
        route: 7,
        // --ignore-user-config skips the user's config.toml; auth still comes
        // from CODEX_HOME. `codex_isolation` covers what it does not.
        args: &[
            "exec",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check",
            "--ephemeral",
            "--ignore-rules",
            "--ignore-user-config",
            "-c",
            "model_reasoning_effort=low",
            "--color",
            "never",
        ],
        model_flag: Some("-m"),
        prompt: Prompt::StdinDash,
        reply: Reply::LastFile,
        auth: Auth::ExitCode(&["login", "status"]),
        login: "codex login",
        // Measured with `codex_isolation` (0.153.4): asked to `cat` a file in its
        // folder, three runs showed no command or tool item and never returned
        // the file's text, and said shell use is unavailable; the same request
        // without the isolation ran two commands and returned it.
        tools: Tools::Disabled,
        // --ephemeral.
        no_transcript: true,
        warm: false,
        slow: false,
        extra_dirs: &[],
        overrides: codex_isolation,
        env: &[],
    },
    Adapter {
        id: "grok",
        name: "Grok",
        binary: "grok",
        route: 8,
        // Plan mode is Grok's no-edit mode; `--no-leader` keeps a request in a
        // process of its own rather than a shared leader outside its group.
        args: &[
            "--reasoning-effort",
            "low",
            "--no-subagents",
            "--no-memory",
            "--disable-web-search",
            "--permission-mode",
            "plan",
            "--no-leader",
        ],
        model_flag: Some("-m"),
        // `--prompt-file`: "Single-turn prompt from a file" (grok --help).
        prompt: Prompt::File("--prompt-file"),
        reply: Reply::Plain,
        auth: Auth::Unknown,
        login: "grok login",
        tools: Tools::ReadOnly,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[".grok/bin"],
        overrides: no_overrides,
        env: &[],
    },
    Adapter {
        id: "antigravity",
        name: "Antigravity",
        binary: "agy",
        route: 9,
        // Plan mode with a sandboxed terminal. `--disable-slash-commands` would
        // turn plan mode off ("--mode plan has no effect while slash command
        // expansion is disabled"); the prompt never starts with a slash anyway.
        args: &[
            "--output-format",
            "json",
            "--effort",
            "low",
            "--mode",
            "plan",
            "--sandbox",
        ],
        model_flag: Some("--model"),
        prompt: Prompt::Arg("-p"),
        reply: Reply::Json,
        auth: Auth::Unknown,
        login: "agy",
        tools: Tools::ReadOnly,
        no_transcript: false,
        warm: false,
        // Measured 12.9 s and 14.4 s for a one-word reply.
        slow: true,
        extra_dirs: &[],
        overrides: no_overrides,
        env: &[],
    },
    Adapter {
        id: "gemini",
        name: "Gemini CLI",
        binary: "gemini",
        route: 10,
        args: &["--output-format", "json"],
        model_flag: Some("-m"),
        // Piped stdin runs headless ("non-TTY environment", geminicli.com/docs/cli/headless).
        prompt: Prompt::Stdin,
        reply: Reply::Json,
        auth: Auth::Unknown,
        login: "gemini",
        tools: Tools::NotEnforced,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[],
        overrides: no_overrides,
        env: &[],
    },
    // Cursor ships this as `agent` and `cursor-agent`. Only the long name is
    // searched: a bare `agent` is also Grok's alias on some machines.
    Adapter {
        id: "cursor",
        name: "Cursor CLI",
        binary: "cursor-agent",
        route: 11,
        args: &["-p", "--output-format", "json", "--mode", "ask"],
        model_flag: Some("--model"),
        prompt: Prompt::Arg(""),
        reply: Reply::Json,
        auth: Auth::Unknown,
        login: "cursor-agent login",
        tools: Tools::ReadOnly,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[".cursor/bin"],
        overrides: no_overrides,
        env: &[],
    },
    Adapter {
        id: "opencode",
        name: "OpenCode",
        binary: "opencode",
        route: 12,
        args: &["run"],
        model_flag: Some("-m"),
        prompt: Prompt::Arg(""),
        reply: Reply::Plain,
        auth: Auth::Unknown,
        login: "opencode auth login",
        tools: Tools::NotEnforced,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[".opencode/bin"],
        overrides: no_overrides,
        env: &[],
    },
    Adapter {
        id: "copilot",
        name: "GitHub Copilot CLI",
        binary: "copilot",
        route: 13,
        args: &["-s", "--no-ask-user"],
        model_flag: Some("--model"),
        // Documented: `echo "..." | copilot`; piped input is ignored only alongside `-p`.
        prompt: Prompt::Stdin,
        reply: Reply::Plain,
        auth: Auth::Unknown,
        login: "copilot",
        tools: Tools::NotEnforced,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[],
        overrides: no_overrides,
        env: &[],
    },
    Adapter {
        id: "qwen",
        name: "Qwen Code",
        binary: "qwen",
        route: 14,
        args: &["--output-format", "json", "--approval-mode", "plan"],
        model_flag: Some("-m"),
        // Documented: `echo "Explain this code" | qwen`.
        prompt: Prompt::Stdin,
        reply: Reply::Json,
        auth: Auth::Unknown,
        login: "qwen",
        tools: Tools::ReadOnly,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[],
        overrides: no_overrides,
        env: &[],
    },
    Adapter {
        id: "kimi",
        name: "Kimi Code",
        binary: "kimi",
        route: 15,
        args: &["--output-format", "text"],
        model_flag: Some("-m"),
        prompt: Prompt::Arg("-p"),
        reply: Reply::Plain,
        auth: Auth::Unknown,
        login: "kimi login",
        tools: Tools::NotEnforced,
        no_transcript: false,
        warm: false,
        slow: false,
        extra_dirs: &[],
        overrides: no_overrides,
        env: &[],
    },
];

pub const RUN_TIMEOUT_SECS: u64 = 90;

impl Provider {
    pub const ALL: [Provider; 10] = [
        Self::Claude,
        Self::Codex,
        Self::Grok,
        Self::Antigravity,
        Self::Gemini,
        Self::Cursor,
        Self::OpenCode,
        Self::Copilot,
        Self::Qwen,
        Self::Kimi,
    ];

    pub fn adapter(self) -> &'static Adapter {
        &ADAPTERS[Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0)]
    }
    pub fn route_id(self) -> u8 {
        self.adapter().route
    }
    pub fn from_route(route: u8) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.route_id() == route)
    }
    /// The one user-visible title for every CLI route, identical to
    /// `CLAUDE_LABEL` in src/providerPolicy.ts (a test keeps them equal).
    /// Anthropic allows saying in plain text that a product runs Claude Code,
    /// but not using the name as part of a feature name, so the title is
    /// generic; the tool's own name appears only in descriptions and status.
    pub fn label(self) -> &'static str {
        "Your own CLI"
    }
    pub fn parse(id: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.adapter().id == id)
            .ok_or_else(|| "Unknown local CLI provider.".to_string())
    }
    pub fn id(self) -> &'static str {
        self.adapter().id
    }
    pub fn name(self) -> &'static str {
        self.adapter().name
    }
    pub fn binary(self) -> &'static str {
        self.adapter().binary
    }
    /// Where the preview says the prompt goes.
    pub fn prompt_channel(self) -> &'static str {
        match self.adapter().prompt {
            Prompt::Stdin | Prompt::StdinDash => "stdin",
            Prompt::File(_) => "file",
            Prompt::Arg(_) => "argument",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliError {
    NotFound,
    Timeout,
    /// A complete sentence written by Jargon.
    Failed(String),
    /// The tool reported an error; its own words, shown as it wrote them.
    Reported(String),
    /// The tool reported a usage or rate limit, in its own words.
    RateLimited(String),
    NotSignedIn,
    Cancelled,
    Malformed,
    Io,
}

impl CliError {
    pub fn message(&self, provider: Provider) -> String {
        match self {
            Self::NotFound => format!("`{}` was not found on this Mac.", provider.binary()),
            Self::Timeout => format!("`{}` did not answer in time.", provider.binary()),
            Self::Failed(reason) => reason.clone(),
            Self::Reported(text) if text.is_empty() => {
                format!("{} reported an error.", provider.name())
            }
            Self::Reported(text) => format!("{} reported: {text}", provider.name()),
            Self::RateLimited(text) if text.is_empty() => {
                format!("{} reached a usage limit.", provider.name())
            }
            Self::RateLimited(text) => {
                format!("{} reached a usage limit: {text}", provider.name())
            }
            Self::NotSignedIn if provider == Provider::Claude => {
                // The terminal tool keeps its own login, separate from the desktop
                // app's. Claude Code's docs also say `--bare` "will become the
                // default for `-p` in a future release" and that bare mode "doesn't
                // use your subscription login" (https://code.claude.com/docs/en/headless),
                // so an API key is named as the other way in.
                "Claude Code in Terminal is signed out (signing in to the desktop app does not count). Open Terminal, run `claude`, type /login and finish in the browser, then test again. An API key set up for Claude Code works too.".into()
            }
            Self::NotSignedIn => format!(
                "{} is not signed in. Run `{}` in Terminal, then test again.",
                provider.name(),
                provider.adapter().login
            ),
            Self::Cancelled => "The request was cancelled.".into(),
            Self::Malformed => format!(
                "`{}` returned output Jargon cannot read.",
                provider.binary()
            ),
            Self::Io => format!("Could not run `{}`.", provider.binary()),
        }
    }
}

pub struct Spec<'a> {
    pub program: &'a Path,
    pub args: Vec<String>,
    pub stdin: Option<&'a str>,
    pub cwd: &'a Path,
    /// Set on top of Jargon's own environment.
    pub env: &'a [(&'a str, &'a str)],
    pub timeout: Duration,
    /// Polled while the process runs; returning true kills it.
    pub cancel: Option<&'a (dyn Fn() -> bool + Sync)>,
}

pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Process seam: production uses `Process`; tests substitute canned results.
pub trait Exec {
    fn run(&self, spec: &Spec) -> Result<Output, CliError>;
}

pub struct Process;

/// Starts `program` as the leader of a new process group, so `kill_group`
/// reaches everything it starts (helpers, MCP servers, shells).
fn spawn_group(
    program: &Path,
    args: &[String],
    cwd: &Path,
    env: &[(&str, &str)],
) -> Result<std::process::Child, CliError> {
    let mut command = Command::new(program);
    // A GUI app's PATH lacks the tool's own folder, where an npm- or
    // version-manager-installed CLI finds `node` and its helpers.
    if let Some(dir) = program.parent().filter(|dir| dir.is_absolute()) {
        let mut path = std::ffi::OsString::from(dir);
        if let Some(rest) = std::env::var_os("PATH") {
            path.push(":");
            path.push(rest);
        }
        command.env("PATH", path);
    }
    command
        .envs(env.iter().copied())
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                CliError::NotFound
            } else {
                CliError::Io
            }
        })
}

/// SIGKILL to the process group a `spawn_group` child leads; a group that is
/// already gone is not an error. Call it before the leader is reaped: until
/// then its zombie holds the pid and group id, so neither can be reissued.
fn kill_group(leader: u32) {
    let Ok(group) = libc::pid_t::try_from(leader) else {
        return;
    };
    // SAFETY: killpg takes no pointers; it only sends a signal.
    unsafe {
        libc::killpg(group, libc::SIGKILL);
    }
}

/// Whether the child `pid` has exited, without reaping it (`WNOWAIT`), so its
/// zombie keeps the pid and group id until `Child::wait`. `block` waits for
/// the exit. A pid this process can no longer wait on counts as exited.
fn exited(pid: u32, block: bool) -> bool {
    let flags = libc::WEXITED | libc::WNOWAIT | if block { 0 } else { libc::WNOHANG };
    loop {
        // SAFETY: an all-zero siginfo_t is a valid value; waitid only writes it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: `info` outlives the call and is the only pointer passed.
        let found = unsafe { libc::waitid(libc::P_PID, pid, &mut info, flags) };
        if found == 0 {
            // SAFETY: waitid filled `info`; with WNOHANG a zero pid means no exit yet.
            return block || unsafe { info.si_pid() } != 0;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return true;
        }
    }
}

fn set_nonblocking(fd: &impl AsRawFd) -> bool {
    let fd = fd.as_raw_fd();
    // SAFETY: fcntl on a descriptor this process owns; no pointers.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        flags >= 0 && libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) >= 0
    }
}

/// Reads what `pipe` has now; closes it (sets `None`) at its end or on an error.
fn read_ready(pipe: &mut Option<impl Read>, into: &mut Vec<u8>) {
    let Some(reader) = pipe.as_mut() else {
        return;
    };
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let room = MAX_OUTPUT.saturating_sub(into.len());
                into.extend_from_slice(&buf[..n.min(room)]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    *pipe = None;
}

/// A running CLI's pipes, all non-blocking, served from one thread by `poll`.
struct Pipes {
    stdin: Option<std::process::ChildStdin>,
    input: Vec<u8>,
    written: usize,
    stdout: Option<std::process::ChildStdout>,
    stderr: Option<std::process::ChildStderr>,
    out: Vec<u8>,
    err: Vec<u8>,
}

impl Pipes {
    fn reading(&self) -> bool {
        self.stdout.is_some() || self.stderr.is_some()
    }

    /// Writes what stdin takes now; closes it once the prompt is in, or when
    /// the CLI stops reading.
    fn write_ready(&mut self) {
        let Some(writer) = self.stdin.as_mut() else {
            return;
        };
        while self.written < self.input.len() {
            match writer.write(&self.input[self.written..]) {
                Ok(n) => self.written += n,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        self.stdin = None;
    }

    /// Waits up to `wait` for any pipe (or `exit`) to be ready, then moves
    /// what it can. True once `exit` is readable: its writer closed it.
    fn poll(&mut self, exit: Option<&std::io::PipeReader>, wait: Duration) -> bool {
        let mut fds = Vec::with_capacity(4);
        let watch = |fd: i32, events: i16| libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        if let Some(exit) = exit {
            fds.push(watch(exit.as_raw_fd(), libc::POLLIN));
        }
        if let Some(pipe) = &self.stdout {
            fds.push(watch(pipe.as_raw_fd(), libc::POLLIN));
        }
        if let Some(pipe) = &self.stderr {
            fds.push(watch(pipe.as_raw_fd(), libc::POLLIN));
        }
        if let Some(pipe) = &self.stdin {
            fds.push(watch(pipe.as_raw_fd(), libc::POLLOUT));
        }
        // Rounded up, so a wait shorter than a millisecond still waits.
        let millis = (wait + Duration::from_micros(999)).as_millis();
        let millis = i32::try_from(millis).unwrap_or(i32::MAX);
        let Ok(count) = libc::nfds_t::try_from(fds.len()) else {
            return false;
        };
        // SAFETY: `fds` is a live, correctly sized array for the whole call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), count, millis) };
        if ready <= 0 {
            return false;
        }
        read_ready(&mut self.stdout, &mut self.out);
        read_ready(&mut self.stderr, &mut self.err);
        self.write_ready();
        exit.is_some() && fds[0].revents != 0
    }
}

impl Exec for Process {
    fn run(&self, spec: &Spec) -> Result<Output, CliError> {
        let mut child = spawn_group(spec.program, &spec.args, spec.cwd, spec.env)?;
        let leader = child.id();
        let pipes = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
            (Some(stdin), Some(stdout), Some(stderr))
                if [
                    set_nonblocking(&stdin),
                    set_nonblocking(&stdout),
                    set_nonblocking(&stderr),
                ]
                .iter()
                .all(|done| *done) =>
            {
                Some(Pipes {
                    stdin: Some(stdin),
                    input: spec.stdin.unwrap_or("").as_bytes().to_vec(),
                    written: 0,
                    stdout: Some(stdout),
                    stderr: Some(stderr),
                    out: Vec::new(),
                    err: Vec::new(),
                })
            }
            _ => None,
        };
        // A thread waits for the exit and reports it by closing its end of a
        // pipe, so one poll sees the exit and the output together.
        let (Some(mut pipes), Ok((exit_seen, exit_signal))) = (pipes, std::io::pipe()) else {
            kill_group(leader);
            let _ = child.wait();
            return Err(CliError::Io);
        };
        let waiter = std::thread::spawn(move || {
            exited(leader, true);
            drop(exit_signal);
        });
        // The prompt goes in as stdin allows; an empty one closes it at once.
        pipes.write_ready();
        let deadline = Instant::now() + spec.timeout;
        let outcome = loop {
            if spec.cancel.is_some_and(|cancelled| cancelled()) {
                break Err(CliError::Cancelled);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break Err(CliError::Timeout);
            }
            let wait = if spec.cancel.is_some() {
                left.min(CANCEL_POLL)
            } else {
                left
            };
            if pipes.poll(Some(&exit_seen), wait) {
                break Ok(());
            }
        };
        // Also after a normal exit: nothing the CLI started outlives the request.
        kill_group(leader);
        pipes.stdin = None;
        let grace = Instant::now() + ESCAPED_GRACE;
        while pipes.reading() {
            let left = grace.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            pipes.poll(None, left);
        }
        // The group is dead, so the waiter has returned or is about to.
        let _ = waiter.join();
        let status = child.wait().map_err(|_| CliError::Io);
        outcome?;
        Ok(Output {
            code: status?.code(),
            stdout: String::from_utf8_lossy(&pipes.out).into_owned(),
            stderr: String::from_utf8_lossy(&pipes.err).into_owned(),
        })
    }
}
/// Candidate install locations, in priority order, excluding the login-shell lookup.
fn fixed_candidates(provider: Provider, home: &Path) -> Vec<PathBuf> {
    let adapter = provider.adapter();
    let mut dirs: Vec<PathBuf> = adapter
        .extra_dirs
        .iter()
        .map(|dir| home.join(dir))
        .collect();
    dirs.extend([
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".npm-global/bin"),
        home.join(".bun/bin"),
        home.join(".volta/bin"),
    ]);
    if let Ok(entries) = std::fs::read_dir(home.join(".nvm/versions/node")) {
        for entry in entries.flatten() {
            dirs.push(entry.path().join("bin"));
        }
    }
    dirs.into_iter()
        .map(|dir| dir.join(adapter.binary))
        .collect()
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && std::fs::metadata(path)
            .map(|meta| meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

/// GUI apps do not inherit the shell PATH, so ask a login shell first.
pub fn locate(exec: &dyn Exec, provider: Provider, home: &Path) -> Option<PathBuf> {
    let script = format!("command -v {}", provider.binary());
    let shell = Spec {
        program: Path::new("/bin/zsh"),
        args: vec!["-lc".into(), script],
        stdin: None,
        cwd: home,
        env: &[],
        timeout: PROBE_TIMEOUT,
        cancel: None,
    };
    if let Ok(output) = exec.run(&shell) {
        if output.code == Some(0) {
            let line = output.stdout.lines().last().unwrap_or("").trim();
            let path = PathBuf::from(line);
            if path.is_absolute() && is_executable(&path) {
                return Some(path);
            }
        }
    }
    fixed_candidates(provider, home)
        .into_iter()
        .find(|path| is_executable(path))
}

/// `locate`, remembered: a hotkey must not wait on a login shell every time.
fn locate_cached(exec: &dyn Exec, provider: Provider, home: &Path) -> Option<PathBuf> {
    static FOUND: OnceLock<Mutex<HashMap<(&'static str, PathBuf), PathBuf>>> = OnceLock::new();
    let cache = FOUND.get_or_init(Default::default);
    let key = (provider.id(), home.to_path_buf());
    let known = cache
        .lock()
        .ok()
        .and_then(|map| map.get(&key).cloned())
        .filter(|path| is_executable(path));
    if known.is_some() {
        return known;
    }
    let found = locate(exec, provider, home)?;
    if let Ok(mut map) = cache.lock() {
        map.insert(key, found.clone());
    }
    Some(found)
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    pub id: String,
    /// The tool's own name, for lines like "Claude Code 2.1".
    pub name: String,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    /// `None` means the CLI could not tell us.
    pub signed_in: Option<bool>,
    /// The binary answered `--version`. This, not `signed_in`, gates the Claude
    /// route: a Claude Code configured with an API key or a third-party provider
    /// is as valid as a subscription login, and its sign-in methods are not ours
    /// to restrict.
    pub runnable: bool,
    /// What a person types in Terminal to sign in.
    pub login: String,
    pub supports_model: bool,
    /// The saved model for this tool, if the person chose one.
    pub model: Option<String>,
    /// A warm process is ready, so a hotkey skips the process start.
    pub warm: bool,
    /// Measured slow for hotkeys (above `SLOW_MILLIS`).
    pub slow: bool,
    /// "disabled", "read-only" or "not enforced".
    pub tools: String,
    /// The tool is run so that it saves no transcript of the request.
    pub no_transcript: bool,
}

pub fn probe(exec: &dyn Exec, provider: Provider, path: &Path, cwd: &Path) -> CliStatus {
    let run = |args: &[&str]| {
        exec.run(&Spec {
            program: path,
            args: args.iter().map(|arg| arg.to_string()).collect(),
            stdin: None,
            cwd,
            env: provider.adapter().env,
            timeout: PROBE_TIMEOUT,
            cancel: None,
        })
    };
    let version = run(&["--version"])
        .ok()
        .filter(|o| o.code == Some(0))
        .map(|o| {
            o.stdout
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .chars()
                .take(80)
                .collect::<String>()
        });
    let signed_in = match provider.adapter().auth {
        Auth::Unknown => None,
        Auth::ClaudeJson => run(&["auth", "status"]).ok().and_then(|o| {
            serde_json::from_str::<Value>(o.stdout.trim())
                .ok()
                .and_then(|value| value["loggedIn"].as_bool())
        }),
        Auth::ExitCode(args) => run(args).ok().map(|o| o.code == Some(0)),
    };
    CliStatus {
        runnable: version.is_some(),
        version,
        signed_in,
        installed: true,
        path: Some(path.display().to_string()),
        ..blank_status(provider)
    }
}

fn blank_status(provider: Provider) -> CliStatus {
    let adapter = provider.adapter();
    CliStatus {
        id: adapter.id.into(),
        name: adapter.name.into(),
        installed: false,
        path: None,
        version: None,
        signed_in: None,
        runnable: false,
        login: adapter.login.into(),
        supports_model: adapter.model_flag.is_some(),
        model: model_for(provider),
        warm: provider.adapter().warm && warm_ready(provider),
        slow: adapter.slow,
        tools: adapter.tools.label().into(),
        no_transcript: adapter.no_transcript,
    }
}

pub fn status(exec: &dyn Exec, provider: Provider, home: &Path, cwd: &Path) -> CliStatus {
    match locate(exec, provider, home) {
        Some(path) => probe(exec, provider, &path, cwd),
        None => blank_status(provider),
    }
}

/// How long a probe result is reused. A probe starts a login shell and runs
/// the tool up to twice, so the panes read this instead of probing each time.
const STATUS_TTL: Duration = Duration::from_secs(30);
/// A missing, broken or signed-out tool is usually being fixed in Terminal
/// right now, so that answer is kept only briefly.
const NEGATIVE_TTL: Duration = Duration::from_secs(2);

fn modified(path: Option<&str>) -> Option<SystemTime> {
    std::fs::metadata(path?)
        .and_then(|meta| meta.modified())
        .ok()
}

struct Probed {
    status: CliStatus,
    /// The binary's modification time when probed: an update re-probes it.
    modified: Option<SystemTime>,
    /// When the probe started.
    at: Instant,
}

/// Probe results per tool, reused for `ttl` while the binary is unchanged.
struct StatusCache {
    /// Held for a whole probe round, so concurrent callers wait for that round
    /// and reuse its results instead of starting their own.
    entries: Mutex<HashMap<&'static str, Probed>>,
    ttl: Duration,
    negative_ttl: Duration,
    /// Reads that found a round in progress and waited for it.
    waited: std::sync::atomic::AtomicUsize,
}

/// A status that blocks the tool: not installed, not runnable or signed out.
fn negative(status: &CliStatus) -> bool {
    !status.installed || !status.runnable || status.signed_in == Some(false)
}

impl StatusCache {
    fn new(ttl: Duration, negative_ttl: Duration) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            ttl,
            negative_ttl,
            waited: Default::default(),
        }
    }

    /// Drops a tool's result, so the next read probes it again.
    fn forget(&self, provider: Provider) {
        self.entries
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(provider.id());
    }

    /// The status of each provider, probing (side by side) only those with no
    /// usable result. `since` discards results from probes that started before
    /// it, for an explicit re-check.
    fn statuses(
        &self,
        exec: &(dyn Exec + Sync),
        providers: &[Provider],
        home: &Path,
        cwd: &Path,
        since: Option<Instant>,
    ) -> Vec<CliStatus> {
        let mut entries = match self.entries.try_lock() {
            Ok(entries) => entries,
            Err(std::sync::TryLockError::Poisoned(poison)) => poison.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                self.waited
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.entries
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
            }
        };
        let now = Instant::now();
        let usable = |probed: &Probed| {
            let ttl = if negative(&probed.status) {
                self.negative_ttl.min(self.ttl)
            } else {
                self.ttl
            };
            now.saturating_duration_since(probed.at) < ttl
                && since.is_none_or(|since| probed.at >= since)
                && probed.modified == modified(probed.status.path.as_deref())
        };
        let stale: Vec<Provider> = providers
            .iter()
            .copied()
            .filter(|provider| !entries.get(provider.id()).is_some_and(usable))
            .collect();
        // `None` for a probe that panicked: not remembered, so the next read retries.
        let probed: Vec<Option<CliStatus>> = std::thread::scope(|scope| {
            let handles: Vec<_> = stale
                .iter()
                .map(|provider| scope.spawn(move || status(exec, *provider, home, cwd)))
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().ok())
                .collect()
        });
        let mut failed = Vec::new();
        for (provider, status) in stale.into_iter().zip(probed) {
            let Some(status) = status else {
                failed.push(provider);
                continue;
            };
            let modified = modified(status.path.as_deref());
            entries.insert(
                provider.id(),
                Probed {
                    status,
                    modified,
                    at: now,
                },
            );
        }
        providers
            .iter()
            .map(|provider| {
                let mut status = match entries.get(provider.id()) {
                    Some(probed) if !failed.contains(provider) => probed.status.clone(),
                    _ => blank_status(*provider),
                };
                // Chosen in Jargon, not probed: always current.
                status.model = model_for(*provider);
                status.warm = provider.adapter().warm && warm_ready(*provider);
                status
            })
            .collect()
    }
}

fn status_cache() -> &'static StatusCache {
    static CACHE: OnceLock<StatusCache> = OnceLock::new();
    CACHE.get_or_init(|| StatusCache::new(STATUS_TTL, NEGATIVE_TTL))
}

/// Every tool's status, from the cache unless `recheck` asks for fresh probes.
pub fn status_all(
    exec: &(dyn Exec + Sync),
    home: &Path,
    cwd: &Path,
    recheck: bool,
) -> Vec<CliStatus> {
    let since = recheck.then(Instant::now);
    status_cache().statuses(exec, &Provider::ALL, home, cwd, since)
}

/// Models are typed by the person, so they are checked before they become an
/// argument: no leading dash (it would read as a flag), no spaces or shell text.
pub fn valid_model(model: &str) -> bool {
    let mut chars = model.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && model.len() <= 100
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/@+-[]".contains(c))
}

/// Saved per-tool model names (`local-cli-models.json` in the app data folder).
#[derive(Default)]
struct ModelStore {
    path: Option<PathBuf>,
    models: HashMap<String, String>,
}

impl ModelStore {
    fn load(path: PathBuf) -> Self {
        let models = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<HashMap<String, String>>(&bytes).ok())
            .map(|map| map.into_iter().filter(|(_, m)| valid_model(m)).collect())
            .unwrap_or_default();
        Self {
            path: Some(path),
            models,
        }
    }
    fn set(&mut self, id: &str, model: &str) -> Result<(), String> {
        let model = model.trim();
        if model.is_empty() {
            self.models.remove(id);
        } else if valid_model(model) {
            self.models.insert(id.to_owned(), model.to_owned());
        } else {
            return Err(
                "A model name uses letters, digits and . _ : / @ + - only, and starts with a letter or digit."
                    .into(),
            );
        }
        self.save()
    }
    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let bytes = serde_json::to_vec(&self.models).map_err(|_| "Could not save the model.")?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, bytes)
            .and_then(|()| std::fs::rename(&temp, path))
            .map_err(|_| "Could not save the model.".to_string())
    }
}

fn models() -> &'static Mutex<ModelStore> {
    static STORE: OnceLock<Mutex<ModelStore>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

/// Loads saved model names; call once at startup with the app data folder.
pub fn init(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut store) = models().lock() {
        *store = ModelStore::load(dir.join("local-cli-models.json"));
    }
}

pub fn model_for(provider: Provider) -> Option<String> {
    models()
        .lock()
        .ok()
        .and_then(|store| store.models.get(provider.id()).cloned())
}

pub fn set_model(provider: Provider, model: &str) -> Result<(), String> {
    if provider.adapter().model_flag.is_none() {
        return Err(format!("{} has no model option.", provider.name()));
    }
    models()
        .lock()
        .map_err(|_| "Models unavailable.".to_string())?
        .set(provider.id(), model)?;
    bump_revision();
    warm_refresh(provider);
    Ok(())
}

pub struct Invocation {
    pub args: Vec<String>,
    pub stdin: Option<String>,
    /// Text for the private prompt file named in `args`, for a `Prompt::File` tool.
    pub file: Option<String>,
}

/// The exact argv, stdin and prompt file for one request. `last` is where a tool
/// that writes its final message to a file should put it; `prompt_file` is where
/// a tool that reads its prompt from a file finds it.
pub fn invocation(
    provider: Provider,
    model: Option<&str>,
    prompt: &str,
    last: &Path,
    prompt_file: &Path,
) -> Result<Invocation, CliError> {
    let adapter = provider.adapter();
    let text = if adapter.tools == Tools::Disabled {
        prompt.to_owned()
    } else {
        format!("{NO_TOOLS_PREAMBLE}{prompt}")
    };
    let mut args: Vec<String> = adapter.args.iter().map(|arg| arg.to_string()).collect();
    args.extend((adapter.overrides)());
    if let (Some(flag), Some(model)) = (adapter.model_flag, model.filter(|m| valid_model(m))) {
        args.extend([flag.to_owned(), model.to_owned()]);
    }
    if adapter.reply == Reply::LastFile {
        args.extend(["--output-last-message".into(), last.display().to_string()]);
    }
    let mut file = None;
    let stdin = match adapter.prompt {
        Prompt::Stdin => Some(text),
        Prompt::StdinDash => {
            args.push("-".into());
            Some(text)
        }
        Prompt::File(flag) => {
            args.extend([flag.to_owned(), prompt_file.display().to_string()]);
            file = Some(text);
            None
        }
        Prompt::Arg(flag) => {
            if text.len() > MAX_ARG_PROMPT {
                return Err(CliError::Failed(format!(
                    "The prompt is too large for {} to take.",
                    adapter.name
                )));
            }
            if !flag.is_empty() {
                args.push(flag.into());
            }
            args.push(text);
            None
        }
    };
    Ok(Invocation { args, stdin, file })
}

/// Models sometimes wrap JSON in a Markdown fence; the compose validator wants bare JSON.
fn unfence(text: &str) -> String {
    let text = text.trim();
    if let Some(body) = text
        .strip_prefix("```")
        .and_then(|inner| inner.strip_suffix("```"))
    {
        let body = body.split_once('\n').map_or(body, |(_, rest)| rest);
        return body.trim().into();
    }
    text.into()
}

/// Words a tool uses when it has no usable login. Applied only to a failure.
/// Bare "login" or "sign in" are left out: they name a command as often as a
/// problem, and dictated text is full of them.
fn looks_unauthenticated(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "not signed in",
        "not logged in",
        "please log in",
        "please sign in",
        // Claude Code: "Invalid API key · Please run /login".
        "run /login",
        "authenticat",
        "unauthorized",
        "unauthenticated",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Words a tool uses when a plan or account ran out of requests. Applied only
/// to a failure; most CLIs report these limits only as prose.
fn looks_rate_limited(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    [
        "usage limit",
        "rate limit",
        "rate_limit",
        "limit reached",
        "hit your limit",
        "quota",
        "too many requests",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// The longest error text passed on; a CLI can print a stack trace.
const MAX_DETAIL: usize = 300;

/// A tool's error text on one line, at most `MAX_DETAIL` characters. Claude
/// Code ends a usage-limit message with `|<reset time in epoch seconds>`, which
/// is machine text, so it is dropped.
fn reported_text(detail: &str) -> String {
    let detail = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    let detail = match detail.rsplit_once('|') {
        Some((text, epoch))
            if !text.trim().is_empty()
                && (9..=11).contains(&epoch.len())
                && epoch.bytes().all(|b| b.is_ascii_digit()) =>
        {
            text.trim_end().to_owned()
        }
        _ => detail,
    };
    detail.chars().take(MAX_DETAIL).collect()
}

/// A failure the tool described in `detail`, typed by what it says.
fn reported(detail: &str) -> CliError {
    let detail = reported_text(detail);
    if looks_rate_limited(&detail) {
        CliError::RateLimited(detail)
    } else if looks_unauthenticated(&detail) {
        CliError::NotSignedIn
    } else {
        CliError::Reported(detail)
    }
}

/// Readable text of an error field: a string, an object's `message`, or a list of either.
fn error_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.trim().to_owned(),
        Value::Array(items) => items
            .iter()
            .map(error_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("; "),
        // An object is read through its text fields; raw JSON is never shown.
        Value::Object(fields) => ["message", "error", "detail", "description"]
            .iter()
            .filter_map(|field| fields.get(*field))
            .map(error_text)
            .find(|text| !text.is_empty())
            .unwrap_or_default(),
        other => other.to_string(),
    }
}

/// What a failed reply says went wrong: the first non-empty error field.
fn error_detail(node: &Value) -> String {
    ["error", "errors", "result", "response", "message"]
        .iter()
        .map(|field| error_text(&node[field]))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

/// The JSON a tool printed: the whole output, or else its last JSON object
/// line, which skips warnings or banners printed before it.
fn last_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    serde_json::from_str(trimmed).ok().or_else(|| {
        trimmed.lines().rev().find_map(|line| {
            serde_json::from_str::<Value>(line.trim())
                .ok()
                .filter(Value::is_object)
        })
    })
}

/// Claude Code `--output-format json`. `is_error` is read first: an error
/// reply may carry its text in `result`, in `errors`, or nowhere. An HTTP 429
/// from the API (`api_error_status`) is a usage limit whatever the text says.
pub fn parse_claude(stdout: &str) -> Result<String, CliError> {
    let value = last_json(stdout).ok_or(CliError::Malformed)?;
    if value["is_error"].as_bool() == Some(true) {
        let detail = error_detail(&value);
        return Err(if value["api_error_status"].as_u64() == Some(429) {
            CliError::RateLimited(reported_text(&detail))
        } else {
            reported(&detail)
        });
    }
    let text = unfence(value["result"].as_str().ok_or(CliError::Malformed)?);
    if text.is_empty() {
        return Err(CliError::Malformed);
    }
    Ok(text)
}

/// Reads the final message from a tool's JSON: one object, an array of events
/// (the last `result` event wins) or JSON lines (the last object line wins).
/// The text is `result` or `response`; `is_error`, `status: ERROR` or a
/// non-empty `error` is a failure.
pub fn parse_json_reply(stdout: &str) -> Result<String, CliError> {
    let value = last_json(stdout).ok_or(CliError::Malformed)?;
    let node = match &value {
        Value::Array(events) => events
            .iter()
            .rev()
            .find(|event| event["type"] == "result")
            .or(events.last())
            .cloned()
            .ok_or(CliError::Malformed)?,
        other => other.clone(),
    };
    let flagged = node["is_error"].as_bool() == Some(true)
        || node["status"]
            .as_str()
            .is_some_and(|status| status.eq_ignore_ascii_case("error"))
        || match &node["error"] {
            Value::Null | Value::Bool(false) => false,
            Value::String(text) => !text.trim().is_empty(),
            Value::Array(items) => !items.is_empty(),
            Value::Object(fields) => !fields.is_empty(),
            _ => true,
        };
    if flagged {
        return Err(reported(&error_detail(&node)));
    }
    let text = node["result"]
        .as_str()
        .or_else(|| node["response"].as_str())
        .ok_or(CliError::Malformed)?;
    let text = unfence(text);
    if text.is_empty() {
        Err(CliError::Malformed)
    } else {
        Ok(text)
    }
}

/// Removes terminal control sequences some tools print even when piped:
/// colour codes (CSI, `ESC [ ... letter`) and titles or links (OSC,
/// `ESC ] ...` ended by BEL or `ESC \`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('[') => {
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' || (next == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub fn parse_plain(stdout: &str) -> Result<String, CliError> {
    let text = unfence(&strip_ansi(stdout));
    if text.is_empty() {
        Err(CliError::Malformed)
    } else {
        Ok(text)
    }
}

pub fn parse_codex(last_message: Option<String>, stdout: &str) -> Result<String, CliError> {
    let text = last_message
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_else(|| stdout.to_owned());
    let text = unfence(&text);
    if text.is_empty() {
        Err(CliError::Malformed)
    } else {
        Ok(text)
    }
}

fn parse_reply(provider: Provider, last: Option<String>, stdout: &str) -> Result<String, CliError> {
    match provider.adapter().reply {
        Reply::Claude => parse_claude(stdout),
        Reply::Json => parse_json_reply(stdout),
        Reply::Plain => parse_plain(stdout),
        Reply::LastFile => parse_codex(last, stdout),
    }
}

/// Writes a prompt file only this user can read (0600), refusing to follow or
/// reuse an existing path.
fn write_private(path: &Path, text: &str) -> Result<(), CliError> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| CliError::Io)?;
    file.write_all(text.as_bytes()).map_err(|_| {
        let _ = std::fs::remove_file(path);
        CliError::Io
    })
}

/// Why a tool that exited non-zero failed, from what it printed: the newest
/// line naming a usage limit or a missing login, read from the end of stderr
/// and then stdout. Lines of the prompt a tool echoes back are skipped, so the
/// dictation cannot decide the outcome.
fn exit_failure(provider: Provider, sent: &str, output: &Output) -> CliError {
    let echoed: std::collections::HashSet<&str> = sent
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let lines: Vec<String> = output
        .stderr
        .lines()
        .rev()
        .chain(output.stdout.lines().rev())
        .map(|line| strip_ansi(line).trim().to_owned())
        .filter(|line| !line.is_empty() && !echoed.contains(line.as_str()))
        .collect();
    for line in &lines {
        if looks_rate_limited(line) {
            return CliError::RateLimited(reported_text(line));
        }
        if looks_unauthenticated(line) {
            return CliError::NotSignedIn;
        }
    }
    let last = output
        .stderr
        .lines()
        .rev()
        .map(|line| strip_ansi(line).trim().to_owned())
        .find(|line| !line.is_empty() && !echoed.contains(line.as_str()));
    CliError::Failed(match last {
        Some(line) => format!(
            "`{}` exited with an error: {}",
            provider.binary(),
            reported_text(&line)
        ),
        None => format!("`{}` exited with an error.", provider.binary()),
    })
}

/// Runs one prompt through the CLI and returns the final message.
#[allow(clippy::too_many_arguments)]
pub fn run_prompt(
    exec: &dyn Exec,
    provider: Provider,
    path: &Path,
    cwd: &Path,
    model: Option<&str>,
    prompt: &str,
    timeout: Duration,
    cancel: Option<&(dyn Fn() -> bool + Sync)>,
) -> Result<String, CliError> {
    if prompt.len() > MAX_PROMPT {
        return Err(CliError::Failed(
            "The prompt is too large for a CLI run.".into(),
        ));
    }
    let id = uuid::Uuid::new_v4();
    let last = cwd.join(format!("jargon-cli-{id}.txt"));
    let prompt_file = cwd.join(format!("jargon-cli-{id}.prompt"));
    let call = invocation(provider, model, prompt, &last, &prompt_file)?;
    let call_text = call
        .stdin
        .clone()
        .or_else(|| call.file.clone())
        .unwrap_or_else(|| prompt.to_owned());
    let written = call
        .file
        .as_deref()
        .map(|text| write_private(&prompt_file, text))
        .transpose();
    let output = written.and_then(|_| {
        exec.run(&Spec {
            program: path,
            args: call.args,
            stdin: call.stdin.as_deref(),
            cwd,
            env: provider.adapter().env,
            timeout,
            cancel,
        })
    });
    if call.file.is_some() {
        let _ = std::fs::remove_file(&prompt_file);
    }
    let file = std::fs::read_to_string(&last).ok();
    let _ = std::fs::remove_file(&last);
    let output = output?;
    if output.code != Some(0) {
        // Tools report failures as JSON or text on stdout even when they exit non-zero.
        if let Err(
            error @ (CliError::Failed(_)
            | CliError::Reported(_)
            | CliError::RateLimited(_)
            | CliError::NotSignedIn),
        ) = parse_reply(provider, None, &output.stdout)
        {
            return Err(error);
        }
        return Err(exit_failure(provider, &call_text, &output));
    }
    parse_reply(provider, file, &output.stdout)
}

/// The arguments for the warm streaming process: the one-shot arguments with
/// the output format switched to stream-json and stream-json input.
fn warm_args(provider: Provider, model: Option<&str>) -> Vec<String> {
    let mut args = Vec::new();
    let mut base = invocation(provider, model, "", Path::new(""), Path::new(""))
        .map_or_else(|_| Vec::new(), |call| call.args);
    let mut iter = base.drain(..);
    while let Some(arg) = iter.next() {
        if arg == "--output-format" {
            let _ = iter.next();
            args.extend(
                [
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                ]
                .map(String::from),
            );
        } else {
            args.push(arg);
        }
    }
    args
}

fn pool() -> &'static warm::Pool {
    static POOL: OnceLock<warm::Pool> = OnceLock::new();
    POOL.get_or_init(|| warm::Pool::new(Arc::new(warm::RealSpawn), warm::Config::default()))
}

fn warm_ready(provider: Provider) -> bool {
    pool().ready()
        && pool()
            .wanted()
            .is_some_and(|plan| plan.provider == provider)
}

/// Keeps a warm process ready while `selected` stays true. Does nothing for a
/// tool without a documented streaming session, and stops any previous one.
pub fn warm_start(provider: Provider, selected: impl Fn() -> bool + Send + 'static) {
    if !provider.adapter().warm {
        pool().set_want(None);
        return;
    }
    std::thread::spawn(move || {
        let (home, Ok(cwd)) = (home(), scratch()) else {
            return;
        };
        let Some(path) = locate_cached(&Process, provider, &home) else {
            return;
        };
        let model = model_for(provider);
        pool().set_want(Some(warm::Plan {
            provider,
            args: warm_args(provider, model.as_deref()),
            model,
            program: path,
            cwd,
        }));
        pool().run_maintainer(&selected);
    });
}

/// Re-plans the warm process after the model changed.
fn warm_refresh(provider: Provider) {
    let Some(plan) = pool().wanted().filter(|plan| plan.provider == provider) else {
        return;
    };
    let model = model_for(provider);
    pool().set_want(Some(warm::Plan {
        args: warm_args(provider, model.as_deref()),
        model,
        ..plan
    }));
}

/// Kills the warm process; called when the person quits.
pub fn warm_stop() {
    pool().shutdown();
}

/// One request on the warm process, if there is one. A warm process answers a
/// single turn and is killed, so no dictation sees another's text.
fn run_warm(
    pool: &warm::Pool,
    provider: Provider,
    model: Option<&str>,
    prompt: &str,
    timeout: Duration,
    cancel: Option<&(dyn Fn() -> bool + Sync)>,
) -> Option<Result<String, CliError>> {
    let mut session = pool.take(provider, model, Instant::now())?;
    let result = session.turn(prompt, timeout, cancel);
    session.kill();
    match &result {
        Ok(_) => pool.record_success(),
        Err(CliError::Io) => pool.record_failure(Instant::now()),
        Err(_) => {}
    }
    Some(result.and_then(|line| parse_claude(&line)))
}

/// Warm if a matching spare is ready, else a cold one-shot run. The flag says
/// which one answered.
#[allow(clippy::too_many_arguments)]
fn run_best(
    exec: &dyn Exec,
    pool: &warm::Pool,
    provider: Provider,
    home: &Path,
    cwd: &Path,
    model: Option<&str>,
    prompt: &str,
    timeout: Duration,
    cancel: Option<&(dyn Fn() -> bool + Sync)>,
) -> (Result<String, CliError>, bool) {
    if provider.adapter().warm && prompt.len() <= MAX_PROMPT {
        if let Some(result) = run_warm(pool, provider, model, prompt, timeout, cancel) {
            forget_if_gone(provider, &result);
            return (result, true);
        }
    }
    let result = locate_cached(exec, provider, home)
        .ok_or(CliError::NotFound)
        .and_then(|path| run_prompt(exec, provider, &path, cwd, model, prompt, timeout, cancel));
    forget_if_gone(provider, &result);
    (result, false)
}

/// A run that found the tool missing or signed out makes its cached status wrong.
fn forget_if_gone(provider: Provider, result: &Result<String, CliError>) {
    if matches!(result, Err(CliError::NotFound | CliError::NotSignedIn)) {
        status_cache().forget(provider);
    }
}

static REVISION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

pub fn bump_revision() {
    REVISION.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}

/// Route identity for the compose pipeline. Origin is a local-process marker, not a URL.
pub fn connection(provider: Provider) -> jargon_compose::Connection {
    let revision = REVISION.load(std::sync::atomic::Ordering::Acquire);
    jargon_compose::Connection {
        connection_profile_id: format!("local-cli-{}", provider.id()),
        model_profile_revision: revision,
        tokenizer_revision: "local-cli-v1".into(),
        approved_origin: format!("local-cli:{}", provider.id()),
        credential_reference: None,
        route_consent_reference: format!("local-cli:{revision}:{}", provider.id()),
        context_tokens: jargon_direct_api::CONTEXT_TOKENS,
        output_tokens: jargon_direct_api::OUTPUT_TOKENS,
    }
}

/// Selection guard. A tool must be installed and runnable. Claude Code needs
/// nothing more: the user may be signed in with a subscription, an API key or a
/// third-party provider, and Anthropic's terms say not to restrict those
/// methods. For the others a status command that says "signed out" blocks, and
/// "cannot tell" does not: a real sign-in problem surfaces on the first run,
/// with the CLI's own message.
pub fn ensure_ready(exec: &(dyn Exec + Sync), provider: Provider) -> Result<(), String> {
    let cwd = scratch()?;
    // A fresh probe: the person may have just signed in or installed it.
    let status = status_cache()
        .statuses(exec, &[provider], &home(), &cwd, Some(Instant::now()))
        .pop()
        .unwrap_or_else(|| blank_status(provider));
    check_ready(provider, &status)
}

fn check_ready(provider: Provider, status: &CliStatus) -> Result<(), String> {
    if !status.installed {
        return Err(format!("`{}` is not installed.", provider.binary()));
    }
    if !status.runnable {
        return Err(format!(
            "`{}` is installed but did not run. Open it once in Terminal.",
            provider.binary()
        ));
    }
    let signed_out = provider != Provider::Claude && status.signed_in == Some(false);
    if signed_out {
        return Err(format!(
            "{} is not signed in. Run `{}` in Terminal.",
            provider.name(),
            provider.adapter().login
        ));
    }
    Ok(())
}

/// Blocking rewrite used by the compose route (call from spawn_blocking).
pub fn rewrite_blocking(
    exec: &dyn Exec,
    provider: Provider,
    prompt: &str,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<String, CliError> {
    let cwd = scratch().map_err(|_| CliError::Io)?;
    run_best(
        exec,
        pool(),
        provider,
        &home(),
        &cwd,
        model_for(provider).as_deref(),
        prompt,
        Duration::from_secs(RUN_TIMEOUT_SECS),
        Some(cancel),
    )
    .0
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn scratch() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("jargon-local-cli");
    std::fs::create_dir_all(&dir).map_err(|_| "Could not prepare a scratch folder.")?;
    // Once per launch: prompt and reply files a crash left behind hold dictated text.
    static SWEPT: OnceLock<()> = OnceLock::new();
    SWEPT.get_or_init(|| sweep(&dir));
    Ok(dir)
}

/// Deletes `jargon-cli-*` files from an earlier run.
fn sweep(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("jargon-cli-")
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[tauri::command]
pub async fn local_cli_ipc(
    app: tauri::AppHandle,
    action: String,
    provider: Option<String>,
    model: Option<String>,
) -> Result<Value, String> {
    if action == "select" {
        use tauri::Manager;
        let provider = Provider::parse(provider.as_deref().unwrap_or(""))?;
        let runtime = app.state::<crate::runtime::Runtime>().inner().clone();
        tauri::async_runtime::spawn_blocking(move || ensure_ready(&Process, provider))
            .await
            .map_err(|_| "Local CLI task failed.".to_string())??;
        runtime.select_cli(&app, provider)?;
        return Ok(Value::from(provider.route_id()));
    }
    if action == "route" {
        use tauri::Manager;
        return Ok(Value::from(
            app.state::<crate::runtime::Runtime>().rewrite_route_id(),
        ));
    }
    if action == "active" {
        use tauri::Manager;
        return Ok(app
            .state::<crate::runtime::Runtime>()
            .cli_provider()
            .map_or(Value::Null, |provider| Value::from(provider.id())));
    }
    if action == "await_warm" {
        // Answers once the selected tool's warm process is ready (true), or
        // after a few seconds (false), so a pane can show it without polling.
        let provider = Provider::parse(provider.as_deref().unwrap_or(""))?;
        return tauri::async_runtime::spawn_blocking(move || {
            Value::Bool(provider.adapter().warm && pool().wait_ready(provider, WARM_WAIT))
        })
        .await
        .map_err(|_| "Local CLI task failed.".to_string());
    }
    if action == "set_model" {
        let provider = Provider::parse(provider.as_deref().unwrap_or(""))?;
        return tauri::async_runtime::spawn_blocking(move || {
            set_model(provider, model.as_deref().unwrap_or(""))?;
            Ok(Value::Null)
        })
        .await
        .map_err(|_| "Local CLI task failed.".to_string())?;
    }
    tauri::async_runtime::spawn_blocking(move || {
        let home = home();
        let cwd = scratch()?;
        match action.as_str() {
            "status" | "recheck" => {
                serde_json::to_value(status_all(&Process, &home, &cwd, action == "recheck"))
                    .map_err(|_| "Could not encode status.".to_string())
            }
            "test" => {
                let provider = Provider::parse(provider.as_deref().unwrap_or(""))?;
                let started = Instant::now();
                let (outcome, warm) = run_best(
                    &Process,
                    pool(),
                    provider,
                    &home,
                    &cwd,
                    model_for(provider).as_deref(),
                    "Reply with the single word: ready",
                    RUN_TIMEOUT,
                    None,
                );
                let millis = started.elapsed().as_millis() as u64;
                Ok(match outcome {
                    Ok(text) => serde_json::json!({
                        "ok": true,
                        "reply": text.chars().take(200).collect::<String>(),
                        "millis": millis,
                        "slow": millis > SLOW_MILLIS,
                        "warm": warm,
                    }),
                    Err(error) => {
                        serde_json::json!({
                            "ok": false,
                            "error": error.message(provider),
                            "millis": millis,
                        })
                    }
                })
            }
            _ => Err("Unknown local CLI action.".into()),
        }
    })
    .await
    .map_err(|_| "Local CLI task failed.".to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;

    /// Canned process results, keyed by call order; records the specs it saw.
    struct Mock {
        results: RefCell<Vec<Result<Output, CliError>>>,
        seen: RefCell<Vec<(Vec<String>, Option<String>)>>,
    }
    impl Mock {
        fn new(mut results: Vec<Result<Output, CliError>>) -> Self {
            results.reverse();
            Self {
                results: RefCell::new(results),
                seen: RefCell::new(vec![]),
            }
        }
    }
    impl Exec for Mock {
        fn run(&self, spec: &Spec) -> Result<Output, CliError> {
            self.seen
                .borrow_mut()
                .push((spec.args.clone(), spec.stdin.map(str::to_owned)));
            self.results
                .borrow_mut()
                .pop()
                .expect("unexpected extra process call")
        }
    }
    fn ok(code: i32, stdout: &str, stderr: &str) -> Result<Output, CliError> {
        Ok(Output {
            code: Some(code),
            stdout: stdout.into(),
            stderr: stderr.into(),
        })
    }
    fn run(provider: Provider, mock: &Mock) -> Result<String, CliError> {
        run_prompt(
            mock,
            provider,
            Path::new("/bin/true"),
            &std::env::temp_dir(),
            None,
            "hi",
            Duration::from_secs(1),
            None,
        )
    }

    // --- argument construction, one row per CLI ---------------------------------

    fn build(provider: Provider, model: Option<&str>) -> Invocation {
        invocation(
            provider,
            model,
            "hello",
            Path::new("/tmp/last.txt"),
            Path::new("/tmp/p.prompt"),
        )
        .unwrap()
    }
    fn after(args: &[String], flag: &str) -> String {
        let at = args.iter().position(|a| a == flag).unwrap_or_else(|| {
            panic!("{flag} missing from {args:?}");
        });
        args[at + 1].clone()
    }

    #[test]
    fn claude_sends_the_prompt_on_stdin_with_tools_off_and_no_bare_mode() {
        let call = build(Provider::Claude, Some("sonnet"));
        assert_eq!(call.stdin.as_deref(), Some("hello"));
        assert_eq!(call.args[0], "-p");
        assert_eq!(
            after(&call.args, "--tools"),
            "",
            "an empty tool list keeps it from acting"
        );
        assert_eq!(after(&call.args, "--model"), "sonnet");
        assert_eq!(after(&call.args, "--output-format"), "json");
        assert!(call.args.contains(&"--no-session-persistence".to_string()));
        assert!(
            !call.args.contains(&"--bare".to_string()),
            "--bare ignores the subscription login"
        );
        assert!(call.args.iter().all(|arg| !arg.contains("hello")));
    }

    #[test]
    fn claude_loads_no_settings_files_cold_or_warm() {
        for args in [
            build(Provider::Claude, None).args,
            warm_args(Provider::Claude, None),
        ] {
            assert_eq!(after(&args, "--setting-sources"), "", "{args:?}");
            assert!(!args.contains(&"--bare".to_string()));
        }
    }

    #[test]
    fn codex_keeps_its_fast_read_only_options_and_closes_on_a_dash() {
        let call = build(Provider::Codex, None);
        assert_eq!(after(&call.args, "--sandbox"), "read-only");
        assert_eq!(after(&call.args, "-c"), "model_reasoning_effort=low");
        for flag in [
            "--skip-git-repo-check",
            "--ephemeral",
            "--ignore-user-config",
            "--ignore-rules",
        ] {
            assert!(call.args.contains(&flag.to_string()), "{flag}");
        }
        assert_eq!(after(&call.args, "--output-last-message"), "/tmp/last.txt");
        assert_eq!(call.args.last().unwrap(), "-");
        assert!(call.stdin.unwrap().ends_with("hello"));
    }

    #[test]
    fn codex_turns_off_every_vetted_feature_and_loads_no_mcp_skills_or_docs() {
        use jargon_domain::invocation_codex::isolated_profile::{CONTENT_SETTINGS, FLAGS};
        let call = build(Provider::Codex, None);
        let settings: Vec<&str> = call
            .args
            .windows(2)
            .filter(|pair| pair[0] == "-c")
            .map(|pair| pair[1].as_str())
            .collect();
        for flag in FLAGS {
            let off = format!("features.{flag}=false");
            assert!(settings.contains(&off.as_str()), "{off}");
        }
        for setting in CONTENT_SETTINGS.iter().chain(&["mcp_servers={}"]) {
            assert!(settings.contains(setting), "{setting}");
        }
        assert!(settings.contains(&"web_search=\"disabled\""));
        assert!(
            !build(Provider::Claude, None)
                .args
                .iter()
                .any(|arg| arg.starts_with("features.")),
            "only Codex takes Codex settings"
        );
    }

    #[test]
    fn argument_clis_put_the_prompt_last_after_their_documented_flag() {
        // Only the tools with no documented stdin or file input.
        // (provider, the flag before the prompt or "", a flag that must be present, model flag)
        let rows = [
            (Provider::Antigravity, "-p", "--effort", "--model"),
            (Provider::Cursor, "", "--mode", "--model"),
            (Provider::OpenCode, "", "run", "-m"),
            (Provider::Kimi, "-p", "--output-format", "-m"),
        ];
        for (provider, flag, required, model_flag) in rows {
            assert_eq!(provider.prompt_channel(), "argument", "{provider:?}");
            let call = build(provider, Some("some-model"));
            assert!(
                call.stdin.is_none() && call.file.is_none(),
                "{provider:?} takes the prompt as an argument"
            );
            let prompt = call.args.last().unwrap();
            assert!(prompt.ends_with("hello"), "{provider:?}");
            assert!(
                prompt.starts_with("Do not run commands"),
                "{provider:?} asks for text only"
            );
            if !flag.is_empty() {
                assert_eq!(call.args[call.args.len() - 2], flag, "{provider:?}");
            }
            assert!(
                call.args.contains(&required.to_string()),
                "{provider:?} {required}"
            );
            assert_eq!(after(&call.args, model_flag), "some-model", "{provider:?}");
            let no_model = build(provider, None);
            assert!(
                !no_model.args.contains(&model_flag.to_string()),
                "{provider:?} without a model"
            );
        }
        assert_eq!(
            after(&build(Provider::Cursor, None).args, "--mode"),
            "ask",
            "read-only"
        );
    }

    #[test]
    fn stdin_and_file_clis_keep_the_prompt_out_of_the_process_arguments() {
        // (provider, a flag that must be present, model flag)
        let stdin_rows = [
            (Provider::Gemini, "--output-format", "-m"),
            (Provider::Copilot, "--no-ask-user", "--model"),
            (Provider::Qwen, "--approval-mode", "-m"),
        ];
        for (provider, required, model_flag) in stdin_rows {
            assert_eq!(provider.prompt_channel(), "stdin", "{provider:?}");
            let call = build(provider, Some("some-model"));
            let stdin = call.stdin.as_deref().unwrap();
            assert!(stdin.starts_with("Do not run commands") && stdin.ends_with("hello"));
            assert!(call.file.is_none());
            // Copilot ignores piped input when `-p` is given; Gemini and Qwen would
            // treat a `-p` value as the prompt.
            assert!(!call.args.contains(&"-p".to_string()), "{provider:?}");
            assert!(call.args.contains(&required.to_string()), "{provider:?}");
            assert_eq!(after(&call.args, model_flag), "some-model", "{provider:?}");
            assert!(call.args.iter().all(|arg| !arg.contains("hello")));
        }
        assert_eq!(
            after(&build(Provider::Qwen, None).args, "--approval-mode"),
            "plan"
        );
        let grok = build(Provider::Grok, Some("some-model"));
        assert_eq!(Provider::Grok.prompt_channel(), "file");
        assert_eq!(after(&grok.args, "--prompt-file"), "/tmp/p.prompt");
        assert!(grok.args.contains(&"--reasoning-effort".to_string()));
        assert_eq!(after(&grok.args, "-m"), "some-model");
        assert!(grok.stdin.is_none());
        assert!(grok.file.as_deref().unwrap().ends_with("hello"));
        assert!(grok.args.iter().all(|arg| !arg.contains("hello")));
    }

    #[test]
    fn cursor_is_found_as_cursor_agent_never_the_bare_agent_alias() {
        assert_eq!(Provider::Cursor.binary(), "cursor-agent");
        assert_eq!(Provider::Antigravity.binary(), "agy");
        for provider in Provider::ALL {
            assert_ne!(provider.binary(), "agent", "Grok installs `agent` too");
        }
    }

    #[test]
    fn a_model_name_cannot_become_a_flag_or_shell_text() {
        for bad in ["-rf", "--yolo", "a b", "x;rm", "", "$(id)", "a\nb"] {
            assert!(!valid_model(bad), "{bad:?}");
            let call = build(Provider::Gemini, Some(bad));
            assert!(!call.args.contains(&bad.to_string()) || bad.is_empty());
            assert!(
                !call.args.contains(&"-m".to_string()),
                "{bad:?} is dropped, not passed"
            );
        }
        for good in [
            "sonnet",
            "gpt-5.1-codex",
            "anthropic/claude-sonnet-4",
            "kimi-code/kimi-for-coding",
            "qwen3-coder-plus",
        ] {
            assert!(valid_model(good), "{good}");
        }
    }

    #[test]
    fn an_oversized_argument_prompt_is_refused_but_stdin_takes_it() {
        let big = "x".repeat(MAX_ARG_PROMPT + 1);
        assert!(matches!(
            invocation(
                Provider::Kimi,
                None,
                &big,
                Path::new("/tmp/l"),
                Path::new("/tmp/p")
            ),
            Err(CliError::Failed(_))
        ));
        for provider in [Provider::Claude, Provider::Gemini, Provider::Grok] {
            assert!(
                invocation(
                    provider,
                    None,
                    &big,
                    Path::new("/tmp/l"),
                    Path::new("/tmp/p")
                )
                .is_ok(),
                "{provider:?}"
            );
        }
    }

    #[test]
    fn only_the_claude_row_has_a_warm_process_and_it_streams_json() {
        for provider in Provider::ALL {
            assert_eq!(
                provider.adapter().warm,
                provider == Provider::Claude,
                "{provider:?}"
            );
        }
        let args = warm_args(Provider::Claude, Some("sonnet"));
        assert_eq!(after(&args, "--input-format"), "stream-json");
        assert_eq!(after(&args, "--output-format"), "stream-json");
        assert!(
            args.contains(&"--verbose".to_string()),
            "stream-json output needs --verbose"
        );
        assert_eq!(after(&args, "--tools"), "");
        assert_eq!(after(&args, "--model"), "sonnet");
        assert!(args.contains(&"--no-session-persistence".to_string()));
        assert!(!args.iter().any(|arg| arg == "json"));
    }

    // --- output parsing ------------------------------------------------------

    #[test]
    fn claude_success_and_malformed_and_error_results() {
        let mock = Mock::new(vec![ok(
            0,
            r#"{"type":"result","is_error":false,"result":" Hello. "}"#,
            "",
        )]);
        assert_eq!(run(Provider::Claude, &mock).unwrap(), "Hello.");
        assert_eq!(mock.seen.borrow()[0].1.as_deref(), Some("hi"));
        for body in ["not json", r#"{"type":"result"}"#, r#"{"result":"   "}"#] {
            let mock = Mock::new(vec![ok(0, body, "")]);
            assert_eq!(
                run(Provider::Claude, &mock),
                Err(CliError::Malformed),
                "{body}"
            );
        }
        let mock = Mock::new(vec![ok(
            1,
            r#"{"is_error":true,"result":"Please run /login"}"#,
            "",
        )]);
        assert_eq!(run(Provider::Claude, &mock), Err(CliError::NotSignedIn));
        // What a logged-out Claude Code 2.1 actually prints.
        assert_eq!(
            parse_claude(
                r#"{"is_error":true,"result":"Failed to authenticate: OAuth session expired and could not be refreshed"}"#
            ),
            Err(CliError::NotSignedIn)
        );
        assert_eq!(
            parse_claude(r#"{"is_error":true,"result":"Overloaded"}"#),
            Err(CliError::Reported("Overloaded".into()))
        );
    }

    #[test]
    fn claude_error_text_reaches_the_person_even_without_a_result_field() {
        let error = parse_claude(
            r#"{"type":"result","subtype":"success","is_error":true,"result":"API Error: 500 {\"type\":\"api_error\"}"}"#,
        )
        .unwrap_err();
        assert_eq!(
            error.message(Provider::Claude),
            r#"Claude Code reported: API Error: 500 {"type":"api_error"}"#
        );
        // An execution error carries `errors` and no `result`.
        assert_eq!(
            parse_claude(
                r#"{"type":"result","subtype":"error_during_execution","is_error":true,"errors":["Model not found:  opus-9"]}"#
            ),
            Err(CliError::Reported("Model not found: opus-9".into()))
        );
        assert_eq!(
            parse_claude(r#"{"type":"result","is_error":true}"#)
                .unwrap_err()
                .message(Provider::Claude),
            "Claude Code reported an error."
        );
    }

    #[test]
    fn a_claude_usage_limit_is_rate_limited_with_its_own_words() {
        for (printed, text) in [
            (
                "Claude AI usage limit reached|1760000000",
                "Claude AI usage limit reached",
            ),
            (
                "You've hit your limit · resets 3pm (Europe/London)",
                "You've hit your limit · resets 3pm (Europe/London)",
            ),
            (
                "5-hour limit reached ∙ resets 8pm",
                "5-hour limit reached ∙ resets 8pm",
            ),
        ] {
            let body = serde_json::json!({"type": "result", "is_error": true, "result": printed});
            let error = parse_claude(&body.to_string()).unwrap_err();
            assert_eq!(error, CliError::RateLimited(text.into()), "{text}");
            assert_eq!(
                error.message(Provider::Claude),
                format!("Claude Code reached a usage limit: {text}")
            );
        }
        // The API status alone is enough.
        assert_eq!(
            parse_claude(
                r#"{"type":"result","is_error":true,"api_error_status":429,"result":"API Error: Request rejected"}"#
            ),
            Err(CliError::RateLimited("API Error: Request rejected".into()))
        );
        // The same reply with a non-zero exit.
        let mock = Mock::new(vec![ok(
            1,
            r#"{"type":"result","is_error":true,"result":"Claude AI usage limit reached|1760000000"}"#,
            "",
        )]);
        assert!(matches!(
            run(Provider::Claude, &mock),
            Err(CliError::RateLimited(_))
        ));
    }

    #[test]
    fn lines_printed_before_the_claude_reply_are_skipped() {
        let stdout = "Warning: update available\n\n{\"type\":\"result\",\"is_error\":false,\"result\":\"Could you send me the file?\"}\n";
        assert_eq!(parse_claude(stdout).unwrap(), "Could you send me the file?");
        assert_eq!(
            parse_claude("note: slow network\n{\"is_error\":true,\"result\":\"Overloaded\"}"),
            Err(CliError::Reported("Overloaded".into()))
        );
        assert_eq!(parse_claude("Warning only\n"), Err(CliError::Malformed));
    }

    #[test]
    fn a_usage_limit_printed_by_any_tool_on_a_failed_exit_is_rate_limited() {
        let mock = Mock::new(vec![ok(
            1,
            "",
            "ERROR: You've hit your usage limit. Try again later.",
        )]);
        assert_eq!(
            run(Provider::Codex, &mock),
            Err(CliError::RateLimited(
                "ERROR: You've hit your usage limit. Try again later.".into()
            ))
        );
    }

    #[test]
    fn error_objects_read_as_text_and_claude_limit_times_are_dropped() {
        assert_eq!(
            parse_json_reply(r#"{"error":{"code":500,"detail":"server busy"}}"#),
            Err(CliError::Reported("server busy".into()))
        );
        assert_eq!(
            parse_json_reply(r#"{"error":{"code":500}}"#),
            Err(CliError::Reported(String::new())),
            "no raw JSON in the notice"
        );
        assert_eq!(
            parse_claude(
                r#"{"is_error":true,"result":"Claude AI usage limit reached|1731020400","api_error_status":429}"#
            ),
            Err(CliError::RateLimited(
                "Claude AI usage limit reached".into()
            ))
        );
        assert_eq!(reported_text("a|b"), "a|b");
    }

    #[test]
    fn json_replies_from_each_vendor_shape_are_read() {
        // Antigravity: {"status":"SUCCESS","response":...}
        assert_eq!(
            parse_json_reply(
                r#"{"conversation_id":"x","status":"SUCCESS","response":"ready\n","num_turns":1}"#
            )
            .unwrap(),
            "ready"
        );
        // Cursor: {"type":"result","result":...}
        assert_eq!(
            parse_json_reply(r#"{"type":"result","subtype":"success","result":"ok"}"#).unwrap(),
            "ok"
        );
        // Gemini: {"response":...,"stats":{},"error":null}
        assert_eq!(
            parse_json_reply(r#"{"response":"hi","stats":{},"error":null}"#).unwrap(),
            "hi"
        );
        // Qwen: an array of events; the result event wins.
        assert_eq!(
            parse_json_reply(r#"[{"type":"system"},{"type":"assistant","message":{}},{"type":"result","result":"done"}]"#).unwrap(),
            "done"
        );
        // JSON lines: the last parseable line wins.
        assert_eq!(
            parse_json_reply("{\"type\":\"init\"}\n{\"type\":\"result\",\"result\":\"fin\"}\n")
                .unwrap(),
            "fin"
        );
        // A fenced JSON answer is unwrapped for the compose validator.
        assert_eq!(
            parse_json_reply("{\"response\":\"```json\\n{\\\"a\\\":1}\\n```\"}").unwrap(),
            "{\"a\":1}"
        );
    }

    #[test]
    fn json_replies_that_report_failure_or_nothing_are_not_success() {
        for body in [
            "",
            "not json",
            "[]",
            r#"{"status":"SUCCESS"}"#,
            r#"{"response":"  "}"#,
        ] {
            assert_eq!(parse_json_reply(body), Err(CliError::Malformed), "{body:?}");
        }
        assert_eq!(
            parse_json_reply(r#"{"status":"ERROR","error":"Not logged in. Run agy to sign in."}"#),
            Err(CliError::NotSignedIn)
        );
        assert_eq!(
            parse_json_reply(r#"{"response":"x","error":{"message":"quota exceeded"}}"#),
            Err(CliError::RateLimited("quota exceeded".into()))
        );
        assert_eq!(
            parse_json_reply(r#"{"is_error":true,"result":"boom"}"#),
            Err(CliError::Reported("boom".into()))
        );
    }

    #[test]
    fn plain_replies_drop_colour_codes_and_fences_and_reject_empty_output() {
        assert_eq!(parse_plain("\u{1b}[32mready\u{1b}[0m\n").unwrap(), "ready");
        assert_eq!(
            parse_plain(
                "\u{1b}]0;title\u{7}\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\ ok\n"
            )
            .unwrap(),
            "link ok",
            "window titles and hyperlinks are dropped too"
        );
        assert_eq!(parse_plain("```json\n{\"a\":1}\n```").unwrap(), "{\"a\":1}");
        assert_eq!(parse_plain(" \n"), Err(CliError::Malformed));
        let mock = Mock::new(vec![ok(0, "final answer\n", "")]);
        assert_eq!(run(Provider::Kimi, &mock).unwrap(), "final answer");
        let mock = Mock::new(vec![ok(0, "final answer\n", "")]);
        assert_eq!(
            run(Provider::Codex, &mock).unwrap(),
            "final answer",
            "codex falls back to stdout"
        );
        let empty = Mock::new(vec![ok(0, "  ", "")]);
        assert_eq!(run(Provider::Codex, &empty), Err(CliError::Malformed));
    }

    #[test]
    fn a_failed_exit_is_judged_by_its_newest_problem_line_never_the_echoed_prompt() {
        // The newest line wins: a sign-in error after an older limit warning.
        let mock = Mock::new(vec![ok(
            1,
            "",
            "warning: rate limit headers missing\nError: Not logged in",
        )]);
        assert_eq!(run(Provider::Kimi, &mock), Err(CliError::NotSignedIn));
        // The line that names the limit is the detail, not the whole output.
        let mock = Mock::new(vec![ok(
            1,
            "",
            "debug: start\nError: You have hit your usage limit, resets 5pm\nbye",
        )]);
        assert_eq!(
            run(Provider::Kimi, &mock),
            Err(CliError::RateLimited(
                "Error: You have hit your usage limit, resets 5pm".into()
            ))
        );
        // A dictation about logging in, echoed back, is not a sign-in failure.
        let echo = Mock::new(vec![ok(
            1,
            "",
            "hi\nPlease log in and check the usage limit\nError: model overloaded",
        )]);
        let error = run_prompt(
            &echo,
            Provider::Copilot,
            Path::new("/bin/true"),
            &std::env::temp_dir(),
            None,
            "Please log in and check the usage limit",
            Duration::from_secs(1),
            None,
        );
        assert!(
            matches!(&error, Err(CliError::Failed(m)) if m.ends_with("Error: model overloaded")),
            "{error:?}"
        );
        // A bare mention of a login command is not a failed login.
        let mock = Mock::new(vec![ok(
            1,
            "",
            "Tip: run `kimi login` to switch accounts\nboom",
        )]);
        assert!(matches!(
            run(Provider::Kimi, &mock),
            Err(CliError::Failed(_))
        ));
    }

    #[test]
    fn nonzero_exit_surfaces_stderr_tail_but_not_as_success() {
        let mock = Mock::new(vec![ok(2, "", "boom: bad flag")]);
        assert!(
            matches!(run(Provider::Codex, &mock), Err(CliError::Failed(m)) if m.contains("bad flag"))
        );
    }

    // --- states: not installed, not signed in, timeout -------------------------

    #[test]
    fn missing_binary_and_timeout_propagate_for_every_cli() {
        for provider in Provider::ALL {
            let mock = Mock::new(vec![Err(CliError::NotFound)]);
            assert_eq!(run(provider, &mock), Err(CliError::NotFound));
            let mock = Mock::new(vec![Err(CliError::Timeout)]);
            assert_eq!(run(provider, &mock), Err(CliError::Timeout));
        }
    }

    #[test]
    fn a_signed_out_tool_is_reported_as_not_signed_in_with_its_login_command() {
        // Grok 0.2: exit 1, the error on stdout as JSON and on stderr as text.
        let mock = Mock::new(vec![ok(
            1,
            r#"{"type":"error","message":"Not signed in. To authenticate without a browser, run:\n  grok login --device-code"}"#,
            "Error: Not signed in.",
        )]);
        let error = run(Provider::Grok, &mock).unwrap_err();
        assert_eq!(error, CliError::NotSignedIn);
        let text = error.message(Provider::Grok);
        assert!(
            text.contains("not signed in") && text.contains("grok login"),
            "{text}"
        );
        let mock = Mock::new(vec![ok(1, "", "Authentication required. Please log in.")]);
        assert_eq!(run(Provider::OpenCode, &mock), Err(CliError::NotSignedIn));
        let mock = Mock::new(vec![ok(
            0,
            r#"{"status":"ERROR","error":"unauthenticated"}"#,
            "",
        )]);
        assert_eq!(
            run(Provider::Antigravity, &mock),
            Err(CliError::NotSignedIn)
        );
        let message = CliError::NotSignedIn.message(Provider::Claude);
        assert!(message.contains("API key") && message.contains("/login"));
    }

    /// Tools with no binary in any fixed folder for `home`, so they probe as missing.
    fn absent(home: &Path) -> Vec<Provider> {
        Provider::ALL
            .into_iter()
            .filter(|provider| {
                !fixed_candidates(*provider, home)
                    .iter()
                    .any(|p| is_executable(p))
            })
            .collect()
    }

    #[test]
    fn status_reports_not_installed_without_probing() {
        let home = std::env::temp_dir().join(format!("jargon-nohome-{}", uuid::Uuid::new_v4()));
        for provider in absent(&home) {
            let mock = Mock::new(vec![ok(1, "", "")]);
            let status = status(&mock, provider, &home, &std::env::temp_dir());
            assert!(!status.installed && status.signed_in.is_none() && !status.runnable);
            assert_eq!(status.id, provider.id());
            assert_eq!(
                status.supports_model,
                provider.adapter().model_flag.is_some()
            );
        }
    }

    #[test]
    fn probe_reads_version_and_signed_in_state() {
        let mock = Mock::new(vec![
            ok(0, "2.1.283 (Claude Code)\n", ""),
            ok(0, r#"{"loggedIn":false}"#, ""),
        ]);
        let s = probe(
            &mock,
            Provider::Claude,
            Path::new("/x/claude"),
            Path::new("/tmp"),
        );
        assert_eq!(s.version.as_deref(), Some("2.1.283 (Claude Code)"));
        assert_eq!(s.signed_in, Some(false));
        assert_eq!(s.name, "Claude Code");
        assert_eq!(mock.seen.borrow()[1].0, ["auth", "status"]);
        let mock = Mock::new(vec![
            ok(0, "codex-cli 0.1\n", ""),
            ok(1, "", "Not logged in"),
        ]);
        let s = probe(
            &mock,
            Provider::Codex,
            Path::new("/x/codex"),
            Path::new("/tmp"),
        );
        assert_eq!(s.signed_in, Some(false));
        // A tool with no status command is probed by --version only.
        let mock = Mock::new(vec![ok(0, "grok 0.2.118\n", "")]);
        let s = probe(
            &mock,
            Provider::Grok,
            Path::new("/x/grok"),
            Path::new("/tmp"),
        );
        assert!(s.runnable && s.signed_in.is_none());
        assert_eq!(mock.seen.borrow().len(), 1);
        let mock = Mock::new(vec![ok(2, "", "bad")]);
        let s = probe(
            &mock,
            Provider::Kimi,
            Path::new("/x/kimi"),
            Path::new("/tmp"),
        );
        assert!(s.installed && !s.runnable && s.version.is_none());
    }

    fn status_of(installed: bool, version: Option<&str>, signed_in: Option<bool>) -> CliStatus {
        CliStatus {
            installed,
            runnable: version.is_some(),
            version: version.map(str::to_owned),
            signed_in,
            ..blank_status(Provider::Claude)
        }
    }

    /// Anthropic: customers "may not remove, disable, or restrict any
    /// authentication method built into it (including ... the user's own API key)".
    #[test]
    fn claude_gate_accepts_any_runnable_install_whatever_its_sign_in_method() {
        for signed_in in [Some(true), Some(false), None] {
            assert!(
                check_ready(Provider::Claude, &status_of(true, Some("2.1"), signed_in)).is_ok(),
                "{signed_in:?}"
            );
        }
        assert!(check_ready(Provider::Claude, &status_of(false, None, None)).is_err());
        assert!(check_ready(Provider::Claude, &status_of(true, None, None)).is_err());
    }

    #[test]
    fn other_clis_block_only_when_they_say_signed_out() {
        for provider in [
            Provider::Codex,
            Provider::Grok,
            Provider::Antigravity,
            Provider::Gemini,
            Provider::Cursor,
            Provider::OpenCode,
            Provider::Copilot,
            Provider::Qwen,
            Provider::Kimi,
        ] {
            assert!(check_ready(provider, &status_of(false, None, None))
                .unwrap_err()
                .contains("not installed"));
            assert!(check_ready(provider, &status_of(true, None, None))
                .unwrap_err()
                .contains("did not run"));
            assert!(
                check_ready(provider, &status_of(true, Some("1"), None)).is_ok(),
                "cannot tell is not a block"
            );
            assert!(check_ready(provider, &status_of(true, Some("1"), Some(true))).is_ok());
            let err = check_ready(provider, &status_of(true, Some("1"), Some(false))).unwrap_err();
            assert!(
                err.contains("not signed in") && err.contains(provider.adapter().login),
                "{err}"
            );
        }
    }

    // --- real processes -------------------------------------------------------

    fn fake_cli(body: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("jargon-fake-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (path, dir)
    }
    fn real(
        provider: Provider,
        path: &Path,
        dir: &Path,
        timeout: Duration,
    ) -> Result<String, CliError> {
        run_prompt(&Process, provider, path, dir, None, "x", timeout, None)
    }

    #[test]
    fn a_finished_process_is_noticed_within_a_few_milliseconds() {
        let (fast, dir) = fake_cli("printf '{\"type\":\"result\",\"result\":\"ok\"}'");
        let times: Vec<Duration> = (0..9)
            .map(|_| {
                let started = Instant::now();
                let _ = real(Provider::Claude, &fast, &dir, Duration::from_secs(5));
                started.elapsed()
            })
            .collect();
        // The fastest of nine runs: a loaded machine slows runs, so only a real delay
        // between exit and notice (a sleep-based poll) fails this.
        let fastest = times.iter().min().copied().unwrap();
        assert!(
            fastest < Duration::from_millis(15),
            "fastest of nine runs took {fastest:?}"
        );
    }

    #[test]
    fn real_process_enforces_timeout_exit_code_and_missing_binary() {
        let (slow, dir) = fake_cli("sleep 5");
        let started = Instant::now();
        assert_eq!(
            real(Provider::Claude, &slow, &dir, Duration::from_millis(300)),
            Err(CliError::Timeout)
        );
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "a hung CLI must be killed"
        );
        let started = Instant::now();
        assert_eq!(
            real(Provider::Grok, &slow, &dir, Duration::from_millis(300)),
            Err(CliError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_secs(3));

        let (bad, dir) = fake_cli("echo oops >&2; exit 3");
        assert!(matches!(
            real(Provider::Claude, &bad, &dir, Duration::from_secs(5)),
            Err(CliError::Failed(_))
        ));

        let (good, dir) = fake_cli(r#"cat >/dev/null; echo '{"result":"ok"}'"#);
        assert_eq!(
            real(Provider::Claude, &good, &dir, Duration::from_secs(5)).unwrap(),
            "ok"
        );
        assert_eq!(
            real(Provider::Cursor, &good, &dir, Duration::from_secs(5)).unwrap(),
            "ok"
        );

        let (plain, dir) = fake_cli(r#"printf 'reply for %s\n' "$#""#);
        assert_eq!(
            real(Provider::Kimi, &plain, &dir, Duration::from_secs(5)).unwrap(),
            "reply for 4"
        );

        let missing = dir.join("nope");
        assert_eq!(
            real(Provider::Claude, &missing, &dir, Duration::from_secs(1)),
            Err(CliError::NotFound)
        );
    }

    #[test]
    fn a_cli_runs_with_its_own_folder_first_on_path_and_its_own_environment() {
        let report = r#"cat >/dev/null; printf '{"result":"%s|%s|%s"}' "${PATH%%:*}" "$DISABLE_AUTOUPDATER" "$CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC""#;
        let (cli, dir) = fake_cli(report);
        let folder = cli.parent().unwrap().display().to_string();
        assert_eq!(
            real(Provider::Claude, &cli, &dir, Duration::from_secs(5)).unwrap(),
            format!("{folder}|1|1")
        );
        let inherited = |name: &str| std::env::var(name).unwrap_or_default();
        assert_eq!(
            real(Provider::Cursor, &cli, &dir, Duration::from_secs(5)).unwrap(),
            format!(
                "{folder}|{}|{}",
                inherited("DISABLE_AUTOUPDATER"),
                inherited("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")
            ),
            "Claude Code's switches are set for Claude Code only"
        );
    }

    #[test]
    fn real_codex_reads_last_message_file_not_progress_noise() {
        let (fake, dir) = fake_cli(
            r#"cat >/dev/null; echo progress; while [ "$1" != "--output-last-message" ]; do shift; done; echo "clean" > "$2""#,
        );
        assert_eq!(
            real(Provider::Codex, &fake, &dir, Duration::from_secs(5)).unwrap(),
            "clean"
        );
    }

    #[test]
    fn real_grok_reads_a_private_prompt_file_that_is_gone_afterwards() {
        // The fake prints the file's mode and contents, so the test sees what the CLI saw.
        let (cli, dir) = fake_cli(
            r#"while [ $# -gt 0 ]; do if [ "$1" = "--prompt-file" ]; then f="$2"; fi; shift; done
stat -f %Lp "$f"; cat "$f""#,
        );
        let reply = run_prompt(
            &Process,
            Provider::Grok,
            &cli,
            &dir,
            None,
            "secret words",
            Duration::from_secs(5),
            None,
        )
        .unwrap();
        assert!(reply.starts_with("600"), "{reply}");
        assert!(reply.ends_with("secret words"), "{reply}");
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".prompt"))
            .collect();
        assert!(left.is_empty(), "the prompt file is deleted");
    }

    #[test]
    fn cancellation_kills_a_running_cli_and_fences_are_stripped() {
        let (slow, dir) = fake_cli("sleep 5");
        let cancelled = || true;
        let started = Instant::now();
        let result = run_prompt(
            &Process,
            Provider::Codex,
            &slow,
            &dir,
            None,
            "x",
            Duration::from_secs(30),
            Some(&cancelled),
        );
        assert_eq!(result, Err(CliError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(unfence("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(unfence(" plain "), "plain");
    }

    /// A fake CLI that leaves `sleep 120` running in the background (holding its
    /// stdout open) before doing `then`; returns its path, folder and pid file.
    fn cli_with_helper(then: &str) -> (PathBuf, PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("jargon-group-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("helper.pid");
        // Written whole, then renamed: a reader never sees an empty pid file.
        let (path, _) = fake_cli(&format!(
            "sleep 120 &\necho $! > '{0}.tmp' && mv '{0}.tmp' '{0}'\n{then}",
            pid_file.display()
        ));
        (path, dir, pid_file)
    }

    /// Whether the helper the fake started has exited, waiting at most a few
    /// seconds for the kernel to tear it down.
    fn helper_gone(pid_file: &Path) -> bool {
        let pid: libc::pid_t = std::fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            // SAFETY: signal 0 only checks that the process exists.
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            if Instant::now() >= deadline {
                // SAFETY: as above; this cleans up after a failing assertion.
                unsafe { libc::kill(pid, libc::SIGKILL) };
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_timeout_kills_everything_the_cli_started() {
        let (cli, dir, pid_file) = cli_with_helper("sleep 30");
        // Long enough for the fake to start its helper on a busy machine.
        let started = Instant::now();
        assert_eq!(
            real(Provider::Kimi, &cli, &dir, Duration::from_secs(5)),
            Err(CliError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(helper_gone(&pid_file), "the helper outlived the timeout");
    }

    #[test]
    fn a_cancel_kills_everything_the_cli_started() {
        let (cli, dir, pid_file) = cli_with_helper("sleep 30");
        let cancelled = || pid_file.exists();
        let result = run_prompt(
            &Process,
            Provider::Kimi,
            &cli,
            &dir,
            None,
            "x",
            Duration::from_secs(30),
            Some(&cancelled),
        );
        assert_eq!(result, Err(CliError::Cancelled));
        assert!(helper_gone(&pid_file), "the helper outlived the cancel");
    }

    #[test]
    fn a_cli_that_leaves_a_helper_behind_still_returns_promptly_and_the_helper_dies() {
        let (cli, dir, pid_file) = cli_with_helper("echo done");
        let started = Instant::now();
        assert_eq!(
            real(Provider::Kimi, &cli, &dir, Duration::from_secs(30)).unwrap(),
            "done"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "waited on a pipe the helper held open"
        );
        assert!(helper_gone(&pid_file));
    }

    #[test]
    fn a_process_that_left_the_group_cannot_hold_the_request_open() {
        // Timed from the fake's own last moment to the return, so a slow process
        // start under load does not count; only waiting on the held pipe does.
        let waits = (0..3).map(|_| {
            let dir = std::env::temp_dir().join(format!("jargon-escape-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let pid_file = dir.join("escaped.pid");
            let end_file = dir.join("end");
            // perl leaves the process group, then holds stdout open for 30 s.
            let (cli, _) = fake_cli(&format!(
                "perl -e 'setpgrp(0, 0); sleep 30' &\necho $! > '{0}.tmp' && mv '{0}.tmp' '{0}'\necho done\nperl -MTime::HiRes=time -e 'printf \"%.6f\", time' > '{1}'",
                pid_file.display(),
                end_file.display()
            ));
            let reply = real(Provider::Kimi, &cli, &dir, Duration::from_secs(30));
            let returned = SystemTime::now();
            let escaped: libc::pid_t = std::fs::read_to_string(&pid_file)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            // SAFETY: cleans up the process this test started.
            unsafe { libc::kill(escaped, libc::SIGKILL) };
            assert_eq!(reply.unwrap(), "done", "output before the exit is kept");
            let end: f64 = std::fs::read_to_string(&end_file).unwrap().parse().unwrap();
            let end = SystemTime::UNIX_EPOCH + Duration::from_secs_f64(end);
            returned.duration_since(end).unwrap_or_default()
        });
        let waited = waits.min().unwrap();
        // The grace and no more: well under the 30 s the holder keeps the pipe.
        assert!(
            waited < ESCAPED_GRACE + Duration::from_millis(400),
            "the held pipe is closed after the grace, waited {waited:?}"
        );
    }

    #[test]
    fn an_exited_child_is_seen_without_being_reaped() {
        let mut child = Command::new("/usr/bin/true").spawn().unwrap();
        assert!(exited(child.id(), true));
        assert!(exited(child.id(), false), "a non-blocking check agrees");
        assert!(
            matches!(child.try_wait(), Ok(Some(status)) if status.success()),
            "the zombie was left for the owner to reap"
        );
        let mut running = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        assert!(!exited(running.id(), false));
        running.kill().unwrap();
        running.wait().unwrap();
    }

    // --- status cache -------------------------------------------------------------

    /// Answers like a tool that is installed and signed in; counts every process run.
    #[derive(Default)]
    struct Counted(std::sync::atomic::AtomicUsize);
    impl Exec for Counted {
        fn run(&self, spec: &Spec) -> Result<Output, CliError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match spec.args.first().map(String::as_str) {
                Some("-lc") => ok(1, "", ""),
                Some("--version") => ok(0, "2.1.0\n", ""),
                _ => ok(0, r#"{"loggedIn":true}"#, ""),
            }
        }
    }
    impl Counted {
        fn calls(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[test]
    fn status_is_probed_once_and_reused_until_a_recheck() {
        let home = std::env::temp_dir().join(format!("jargon-nohome-{}", uuid::Uuid::new_v4()));
        let tools = absent(&home);
        let cwd = std::env::temp_dir();
        let cache = StatusCache::new(Duration::from_secs(60), Duration::from_secs(60));
        let exec = Counted::default();
        let first = cache.statuses(&exec, &tools, &home, &cwd, None);
        assert_eq!(exec.calls(), tools.len(), "one login-shell lookup each");
        assert_eq!(cache.statuses(&exec, &tools, &home, &cwd, None), first);
        assert_eq!(exec.calls(), tools.len(), "a second read probes nothing");
        cache.statuses(&exec, &tools, &home, &cwd, Some(Instant::now()));
        assert_eq!(exec.calls(), 2 * tools.len(), "a recheck probes again");
        let expired = StatusCache::new(Duration::ZERO, Duration::ZERO);
        expired.statuses(&exec, &tools, &home, &cwd, None);
        expired.statuses(&exec, &tools, &home, &cwd, None);
        assert_eq!(exec.calls(), 4 * tools.len(), "an old result is not reused");
    }

    #[test]
    fn an_updated_binary_is_probed_again() {
        let home = std::env::temp_dir().join(format!("jargon-home-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        let bin = home.join(".local/bin/claude");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cwd = std::env::temp_dir();
        let cache = StatusCache::new(Duration::from_secs(60), Duration::from_secs(60));
        let exec = Counted::default();
        let status = cache.statuses(&exec, &[Provider::Claude], &home, &cwd, None);
        assert!(status[0].installed && status[0].signed_in == Some(true));
        assert_eq!(exec.calls(), 3, "lookup, --version, auth status");
        cache.statuses(&exec, &[Provider::Claude], &home, &cwd, None);
        assert_eq!(exec.calls(), 3);
        std::fs::File::options()
            .write(true)
            .open(&bin)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(60))
            .unwrap();
        cache.statuses(&exec, &[Provider::Claude], &home, &cwd, None);
        assert_eq!(exec.calls(), 6, "a new modification time re-probes");
    }

    #[test]
    fn a_missing_or_signed_out_answer_is_kept_only_briefly() {
        let home = std::env::temp_dir().join(format!("jargon-nohome-{}", uuid::Uuid::new_v4()));
        let tools = absent(&home);
        let cwd = std::env::temp_dir();
        let exec = Counted::default();
        let cache = StatusCache::new(Duration::from_secs(60), Duration::ZERO);
        cache.statuses(&exec, &tools, &home, &cwd, None);
        cache.statuses(&exec, &tools, &home, &cwd, None);
        assert_eq!(
            exec.calls(),
            2 * tools.len(),
            "not installed is probed again"
        );
    }

    #[test]
    fn a_run_that_finds_the_tool_signed_out_drops_its_cached_status() {
        let home = std::env::temp_dir().join(format!("jargon-home-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        let bin = home.join(".local/bin/kimi");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cwd = std::env::temp_dir();
        let exec = Counted::default();
        let read = || status_cache().statuses(&exec, &[Provider::Kimi], &home, &cwd, None);
        assert!(read()[0].runnable);
        let probes = exec.calls();
        read();
        assert_eq!(exec.calls(), probes, "a working tool is cached");
        let signed_out = Mock::new(vec![ok(1, "", ""), ok(1, "", "Error: Not logged in")]);
        let (result, _) = run_best(
            &signed_out,
            &rig(Ok(RESULT_LINE.into())).pool,
            Provider::Kimi,
            &home,
            &cwd,
            None,
            "x",
            Duration::from_secs(1),
            None,
        );
        assert_eq!(result, Err(CliError::NotSignedIn));
        read();
        assert!(exec.calls() > probes, "the next read probes again");
    }

    /// Panics on the first process run, then answers like `Counted`.
    #[derive(Default)]
    struct PanicsOnce(Counted, std::sync::atomic::AtomicBool);
    impl Exec for PanicsOnce {
        fn run(&self, spec: &Spec) -> Result<Output, CliError> {
            if !self.1.swap(true, std::sync::atomic::Ordering::SeqCst) {
                panic!("a probe that panics");
            }
            self.0.run(spec)
        }
    }

    #[test]
    fn a_probe_that_panicked_is_not_remembered() {
        let home = std::env::temp_dir().join(format!("jargon-nohome-{}", uuid::Uuid::new_v4()));
        let cwd = std::env::temp_dir();
        let cache = StatusCache::new(Duration::from_secs(60), Duration::from_secs(60));
        let exec = PanicsOnce::default();
        let first = cache.statuses(&exec, &[Provider::Kimi], &home, &cwd, None);
        assert_eq!(first, vec![blank_status(Provider::Kimi)]);
        cache.statuses(&exec, &[Provider::Kimi], &home, &cwd, None);
        assert_eq!(exec.0.calls(), 1, "the second read probed again");
    }

    /// Blocks every process run until the test opens the gate.
    struct Gated {
        calls: std::sync::atomic::AtomicUsize,
        first: Mutex<Option<mpsc::Sender<()>>>,
        open: (Mutex<bool>, std::sync::Condvar),
    }
    impl Exec for Gated {
        fn run(&self, _spec: &Spec) -> Result<Output, CliError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Some(started) = self.first.lock().unwrap().take() {
                started.send(()).unwrap();
            }
            let (open, opened) = &self.open;
            let mut open = open.lock().unwrap();
            while !*open {
                open = opened.wait(open).unwrap();
            }
            ok(1, "", "")
        }
    }

    #[test]
    fn concurrent_status_reads_share_one_probe_round() {
        let home = std::env::temp_dir().join(format!("jargon-nohome-{}", uuid::Uuid::new_v4()));
        let tools = absent(&home);
        let cwd = std::env::temp_dir();
        let cache = StatusCache::new(Duration::from_secs(60), Duration::from_secs(60));
        let (started, probing) = mpsc::channel();
        let exec = Gated {
            calls: Default::default(),
            first: Mutex::new(Some(started)),
            open: Default::default(),
        };
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| cache.statuses(&exec, &tools, &home, &cwd, None));
            probing.recv().unwrap();
            let b = scope.spawn(|| cache.statuses(&exec, &tools, &home, &cwd, None));
            // Open the gate only once the second read is waiting on the round, or
            // has started probing on its own (which the count below then catches).
            let deadline = Instant::now() + Duration::from_secs(5);
            while cache.waited.load(std::sync::atomic::Ordering::SeqCst) == 0
                && exec.calls.load(std::sync::atomic::Ordering::SeqCst) <= tools.len()
                && Instant::now() < deadline
            {
                std::thread::yield_now();
            }
            *exec.open.0.lock().unwrap() = true;
            exec.open.1.notify_all();
            (a.join().unwrap(), b.join().unwrap())
        });
        assert_eq!(a, b);
        assert_eq!(
            exec.calls.load(std::sync::atomic::Ordering::SeqCst),
            tools.len(),
            "the second read waited for the first round"
        );
    }

    // --- warm path with fakes ---------------------------------------------------

    struct WarmFake {
        reply: Result<String, CliError>,
        killed: Arc<std::sync::atomic::AtomicUsize>,
        prompts: Arc<Mutex<Vec<String>>>,
        used: bool,
    }
    impl warm::Session for WarmFake {
        fn alive(&mut self) -> bool {
            true
        }
        fn turn(
            &mut self,
            prompt: &str,
            _t: Duration,
            _c: Option<&(dyn Fn() -> bool + Sync)>,
        ) -> Result<String, CliError> {
            assert!(!self.used, "a process answers one turn");
            self.used = true;
            self.prompts.lock().unwrap().push(prompt.to_owned());
            match &self.reply {
                Ok(line) => Ok(line.clone()),
                Err(CliError::Io) => Err(CliError::Io),
                Err(_) => Err(CliError::Timeout),
            }
        }
        fn kill(&mut self) {
            self.killed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    struct WarmSpawner {
        reply: Result<String, CliError>,
        spawned: Arc<std::sync::atomic::AtomicUsize>,
        killed: Arc<std::sync::atomic::AtomicUsize>,
        prompts: Arc<Mutex<Vec<String>>>,
    }
    impl warm::Spawn for WarmSpawner {
        fn spawn(&self, _plan: &warm::Plan) -> Result<Box<dyn warm::Session>, CliError> {
            self.spawned
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Box::new(WarmFake {
                reply: match &self.reply {
                    Ok(line) => Ok(line.clone()),
                    Err(CliError::Io) => Err(CliError::Io),
                    Err(_) => Err(CliError::Timeout),
                },
                killed: self.killed.clone(),
                prompts: self.prompts.clone(),
                used: false,
            }))
        }
    }
    struct WarmRig {
        pool: warm::Pool,
        spawned: Arc<std::sync::atomic::AtomicUsize>,
        killed: Arc<std::sync::atomic::AtomicUsize>,
        prompts: Arc<Mutex<Vec<String>>>,
    }
    fn rig(reply: Result<String, CliError>) -> WarmRig {
        let spawned = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let killed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let prompts = Arc::new(Mutex::new(vec![]));
        let spawner = Arc::new(WarmSpawner {
            reply,
            spawned: spawned.clone(),
            killed: killed.clone(),
            prompts: prompts.clone(),
        });
        // No periodic pass: only a take (or a want change) wakes the maintainer,
        // so a test that relies on it reacting at once cannot pass by polling.
        let pool = warm::Pool::new(
            spawner,
            warm::Config {
                poll: Duration::from_secs(3600),
                ..warm::Config::default()
            },
        );
        pool.set_want(Some(warm::Plan {
            provider: Provider::Claude,
            model: None,
            program: PathBuf::from("/x/claude"),
            args: warm_args(Provider::Claude, None),
            cwd: std::env::temp_dir(),
        }));
        pool.tick(Instant::now());
        WarmRig {
            pool,
            spawned,
            killed,
            prompts,
        }
    }
    fn count(n: &Arc<std::sync::atomic::AtomicUsize>) -> usize {
        n.load(std::sync::atomic::Ordering::SeqCst)
    }
    const RESULT_LINE: &str = r#"{"type":"result","is_error":false,"result":" warm answer "}"#;

    #[test]
    fn a_warm_request_skips_the_process_start_and_needs_no_exec_call() {
        let rig = rig(Ok(RESULT_LINE.into()));
        let mock = Mock::new(vec![]); // any Exec call would panic
        let (result, warm) = run_best(
            &mock,
            &rig.pool,
            Provider::Claude,
            Path::new("/nonexistent-home"),
            &std::env::temp_dir(),
            None,
            "first dictation",
            Duration::from_secs(1),
            None,
        );
        assert!(warm);
        assert_eq!(result.unwrap(), "warm answer");
        assert!(mock.seen.borrow().is_empty());
        assert_eq!(rig.prompts.lock().unwrap().as_slice(), ["first dictation"]);
    }

    #[test]
    fn every_warm_request_gets_a_fresh_process_so_no_dictation_sees_another() {
        let rig = rig(Ok(RESULT_LINE.into()));
        let mock = Mock::new(vec![]);
        for text in ["private one", "private two"] {
            let (result, warm) = run_best(
                &mock,
                &rig.pool,
                Provider::Claude,
                Path::new("/x"),
                &std::env::temp_dir(),
                None,
                text,
                Duration::from_secs(1),
                None,
            );
            assert!(warm && result.is_ok());
            assert_eq!(
                count(&rig.killed),
                if text == "private one" { 1 } else { 2 },
                "the used process is killed"
            );
            rig.pool.tick(Instant::now()); // the maintainer's replacement
        }
        assert_eq!(
            count(&rig.spawned),
            3,
            "one spare plus a replacement after each request"
        );
        assert_eq!(
            rig.prompts.lock().unwrap().as_slice(),
            ["private one", "private two"]
        );
    }

    /// Back-to-back requests with the real maintainer: each one takes the spare
    /// and the maintainer starts the next at once, so none of them runs cold.
    #[test]
    fn back_to_back_requests_stay_warm() {
        let rig = rig(Ok(RESULT_LINE.into()));
        let selected = std::sync::atomic::AtomicBool::new(true);
        let mock = Mock::new(vec![]); // a cold run would call it and panic
        /// Stops the maintainer however the test ends, so a failure cannot hang it.
        struct Stop<'a>(&'a warm::Pool, &'a std::sync::atomic::AtomicBool);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.1.store(false, std::sync::atomic::Ordering::SeqCst);
                self.0.set_want(None);
            }
        }
        std::thread::scope(|scope| {
            scope.spawn(|| {
                rig.pool
                    .run_maintainer(&|| selected.load(std::sync::atomic::Ordering::SeqCst))
            });
            let _stop = Stop(&rig.pool, &selected);
            for (n, text) in ["one", "two", "three"].into_iter().enumerate() {
                // The maintainer reacts to the previous take; wait for its replacement.
                let deadline = Instant::now() + Duration::from_secs(5);
                while count(&rig.spawned) < n + 1 && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                while !rig.pool.ready() && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                let (result, warm) = run_best(
                    &mock,
                    &rig.pool,
                    Provider::Claude,
                    Path::new("/x"),
                    &std::env::temp_dir(),
                    None,
                    text,
                    Duration::from_secs(1),
                    None,
                );
                assert!(warm, "request {text} ran cold");
                assert_eq!(result.unwrap(), "warm answer");
            }
        });
        assert_eq!(
            rig.prompts.lock().unwrap().as_slice(),
            ["one", "two", "three"]
        );
    }

    #[test]
    fn without_a_spare_the_request_runs_cold_on_the_exec() {
        let rig = rig(Ok(RESULT_LINE.into()));
        assert!(rig
            .pool
            .take(Provider::Claude, None, Instant::now())
            .is_some());
        let home = std::env::temp_dir().join(format!("jargon-cold-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        let bin = home.join(".local/bin/claude");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mock = Mock::new(vec![
            ok(1, "", ""), // the login-shell lookup finds nothing, the fixed folder does
            ok(
                0,
                r#"{"type":"result","is_error":false,"result":"cold answer"}"#,
                "",
            ),
        ]);
        let (result, warm) = run_best(
            &mock,
            &rig.pool,
            Provider::Claude,
            &home,
            &std::env::temp_dir(),
            None,
            "hi",
            Duration::from_secs(1),
            None,
        );
        assert!(!warm);
        assert_eq!(result.unwrap(), "cold answer");
        assert_eq!(mock.seen.borrow()[1].1.as_deref(), Some("hi"));
    }

    #[test]
    fn a_different_model_never_uses_the_warm_process() {
        let rig = rig(Ok(RESULT_LINE.into()));
        let home = std::env::temp_dir().join(format!("jargon-nohome-{}", uuid::Uuid::new_v4()));
        let mock = Mock::new(vec![ok(1, "", "")]);
        let (result, warm) = run_best(
            &mock,
            &rig.pool,
            Provider::Claude,
            &home,
            &std::env::temp_dir(),
            Some("opus"),
            "hi",
            Duration::from_secs(1),
            None,
        );
        assert!(!warm);
        assert_eq!(result, Err(CliError::NotFound));
    }

    #[test]
    fn a_warm_process_that_times_out_or_dies_reports_it_and_the_pool_backs_off() {
        let rig = rig(Err(CliError::Io));
        let mock = Mock::new(vec![]);
        let (result, warm) = run_best(
            &mock,
            &rig.pool,
            Provider::Claude,
            Path::new("/x"),
            &std::env::temp_dir(),
            None,
            "hi",
            Duration::from_secs(1),
            None,
        );
        assert!(warm);
        assert_eq!(result, Err(CliError::Io));
        let before = count(&rig.spawned);
        rig.pool.tick(Instant::now());
        assert_eq!(
            count(&rig.spawned),
            before,
            "no immediate restart storm after a crash"
        );
        let slow = self::rig(Err(CliError::Timeout));
        let (result, _) = run_best(
            &mock,
            &slow.pool,
            Provider::Claude,
            Path::new("/x"),
            &std::env::temp_dir(),
            None,
            "hi",
            Duration::from_secs(1),
            None,
        );
        assert_eq!(result, Err(CliError::Timeout));
    }

    #[test]
    fn a_warm_login_failure_reads_as_not_signed_in() {
        let rig = rig(Ok(r#"{"type":"result","is_error":true,"result":"Failed to authenticate: OAuth session expired"}"#.into()));
        let mock = Mock::new(vec![]);
        let (result, warm) = run_best(
            &mock,
            &rig.pool,
            Provider::Claude,
            Path::new("/x"),
            &std::env::temp_dir(),
            None,
            "hi",
            Duration::from_secs(1),
            None,
        );
        assert!(warm);
        assert_eq!(result, Err(CliError::NotSignedIn));
    }

    #[test]
    fn deselecting_the_cli_route_kills_the_warm_process() {
        let rig = rig(Ok(RESULT_LINE.into()));
        assert!(rig.pool.ready());
        rig.pool.set_want(None);
        assert!(!rig.pool.ready());
        assert_eq!(count(&rig.killed), 1);
    }

    // --- saved models -------------------------------------------------------------

    #[test]
    fn models_are_saved_per_cli_validated_and_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("jargon-models-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("local-cli-models.json");
        let mut store = ModelStore::load(path.clone());
        store.set("grok", "grok-4").unwrap();
        store.set("claude", "sonnet").unwrap();
        assert!(store
            .set("claude", "--dangerously-skip-permissions")
            .is_err());
        assert_eq!(
            store.models.get("claude").unwrap(),
            "sonnet",
            "a bad value changes nothing"
        );
        let reloaded = ModelStore::load(path.clone());
        assert_eq!(reloaded.models.get("grok").unwrap(), "grok-4");
        let mut reloaded = reloaded;
        reloaded.set("grok", "  ").unwrap();
        assert!(
            !ModelStore::load(path).models.contains_key("grok"),
            "an empty name clears it"
        );
    }

    // --- routes, labels -----------------------------------------------------------

    #[test]
    fn route_ids_are_unique_and_round_trip_and_the_connection_is_a_local_marker() {
        let mut seen = std::collections::HashSet::new();
        for provider in Provider::ALL {
            assert!(seen.insert(provider.route_id()), "{provider:?}");
            assert!(provider.route_id() >= 6, "0 to 5 are other providers");
            assert_eq!(Provider::parse(provider.id()), Ok(provider));
            assert_eq!(Provider::from_route(provider.route_id()), Some(provider));
            assert!(connection(provider)
                .approved_origin
                .starts_with("local-cli:"));
        }
        assert_eq!(Provider::from_route(5), None);
        assert!(Provider::parse("nonsense").is_err());
        let before = connection(Provider::Claude).model_profile_revision;
        bump_revision();
        assert!(connection(Provider::Claude).model_profile_revision > before);
    }

    #[test]
    fn every_cli_shares_the_one_generic_title() {
        for provider in Provider::ALL {
            assert_eq!(provider.label(), "Your own CLI");
        }
    }

    #[test]
    fn only_documented_tool_restrictions_and_transcript_settings_are_claimed() {
        assert_eq!(Provider::Claude.adapter().tools, Tools::Disabled);
        assert_eq!(Provider::Codex.adapter().tools, Tools::Disabled);
        assert_eq!(
            after(&build(Provider::Codex, None).args, "--sandbox"),
            "read-only"
        );
        assert_eq!(
            build(Provider::Codex, None).stdin.as_deref(),
            Some("hello"),
            "no tools, so no request to avoid them"
        );
        for (provider, mode) in [
            (Provider::Grok, ("--permission-mode", "plan")),
            (Provider::Antigravity, ("--mode", "plan")),
            (Provider::Cursor, ("--mode", "ask")),
            (Provider::Qwen, ("--approval-mode", "plan")),
        ] {
            assert_eq!(provider.adapter().tools, Tools::ReadOnly, "{provider:?}");
            assert_eq!(after(&build(provider, None).args, mode.0), mode.1);
        }
        for provider in [
            Provider::Gemini,
            Provider::OpenCode,
            Provider::Copilot,
            Provider::Kimi,
        ] {
            assert_eq!(provider.adapter().tools, Tools::NotEnforced, "{provider:?}");
        }
        let antigravity = build(Provider::Antigravity, None).args;
        assert!(antigravity.contains(&"--sandbox".to_string()));
        assert!(
            !antigravity.contains(&"--disable-slash-commands".to_string()),
            "it turns plan mode off"
        );
        let grok = build(Provider::Grok, None).args;
        assert!(grok.contains(&"--no-leader".to_string()));
        assert!(
            !grok.contains(&"--no-plan".to_string()),
            "it contradicts plan mode"
        );
        for provider in Provider::ALL {
            let flag = match provider {
                Provider::Claude => Some("--no-session-persistence"),
                Provider::Codex => Some("--ephemeral"),
                _ => None,
            };
            assert_eq!(
                provider.adapter().no_transcript,
                flag.is_some(),
                "{provider:?}"
            );
            if let Some(flag) = flag {
                assert!(build(provider, None).args.contains(&flag.to_string()));
            }
            let status = blank_status(provider);
            assert_eq!(status.tools, provider.adapter().tools.label());
            assert_eq!(status.no_transcript, provider.adapter().no_transcript);
        }
    }

    /// Cold `claude -p` against the warm stream-json process, on the installed
    /// binary: `cargo test live_claude_warm -- --ignored --nocapture`. A signed-out
    /// Claude answers with its login error, which still times the process start.
    #[test]
    #[ignore]
    fn live_claude_warm() {
        let home = home();
        let cwd = scratch().unwrap();
        let Some(path) = locate(&Process, Provider::Claude, &home) else {
            println!("claude not found");
            return;
        };
        let pool = warm::Pool::new(Arc::new(warm::RealSpawn), warm::Config::default());
        pool.set_want(Some(warm::Plan {
            provider: Provider::Claude,
            model: None,
            program: path.clone(),
            args: warm_args(Provider::Claude, None),
            cwd: cwd.clone(),
        }));
        let prompt = "Reply with the single word: ready";
        for round in 1..=3 {
            let started = Instant::now();
            let cold = run_prompt(
                &Process,
                Provider::Claude,
                &path,
                &cwd,
                None,
                prompt,
                RUN_TIMEOUT,
                None,
            );
            println!(
                "round {round} cold {:>6} ms {:?}",
                started.elapsed().as_millis(),
                cold
            );
            pool.tick(Instant::now());
            std::thread::sleep(Duration::from_secs(2)); // an idle spare, as between hotkeys
            let started = Instant::now();
            let (warm_result, was_warm) = run_best(
                &Process,
                &pool,
                Provider::Claude,
                &home,
                &cwd,
                None,
                prompt,
                RUN_TIMEOUT,
                None,
            );
            println!(
                "round {round} warm {:>6} ms warm={was_warm} {:?}",
                started.elapsed().as_millis(),
                warm_result
            );
            pool.tick(Instant::now());
        }
        pool.shutdown();
    }

    /// Run by hand against the CLIs installed on this Mac:
    /// `cargo test live_latency -- --ignored --nocapture`. It sends one tiny
    /// neutral prompt to each, so it is never part of the normal run.
    #[test]
    #[ignore]
    fn live_latency() {
        let home = home();
        let cwd = scratch().unwrap();
        for provider in Provider::ALL {
            let Some(path) = locate(&Process, provider, &home) else {
                println!("{:<12} not found", provider.id());
                continue;
            };
            let started = Instant::now();
            let result = run_prompt(
                &Process,
                provider,
                &path,
                &cwd,
                None,
                "Reply with the single word: ready",
                RUN_TIMEOUT,
                None,
            );
            println!(
                "{:<12} {:>6} ms  {:?}",
                provider.id(),
                started.elapsed().as_millis(),
                result.map_err(|e| e.message(provider))
            );
        }
    }
}
