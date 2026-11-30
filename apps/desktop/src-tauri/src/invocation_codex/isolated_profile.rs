//! Candidate isolated Codex profile. Production invocation remains gated pending review.
use super::{file_hash, hex, open_regular, Error};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
/// Settings that keep web search, notifications, project docs and skill text
/// out of a run. The local CLI route passes the same ones.
pub const CONTENT_SETTINGS: &[&str] = &[
    "web_search=\"disabled\"",
    "notify=[]",
    "project_doc_max_bytes=0",
    "skills.include_instructions=false",
    "skills.bundled.enabled=false",
];
/// Pinned 0.153.4 config schema feature inventory. Unknown/new flags fail validation.
/// The local CLI route turns every one of them off too.
pub const FLAGS: &[&str] = &[
    "apply_patch_freeform",
    "apply_patch_preserve_line_endings",
    "apply_patch_streaming_events",
    "apps",
    "apps_mcp_path_override",
    "auth_elicitation",
    "background_paginated_rollout_migration",
    "bedrock_setup_wizard",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "chronicle",
    "code_mode",
    "code_mode_buffered_exec",
    "code_mode_host",
    "code_mode_interrupt",
    "code_mode_only",
    "code_mode_prewarm",
    "codex_git_commit",
    "codex_hooks",
    "collab",
    "collaboration_modes",
    "compaction_image_budget",
    "computer_use",
    "concurrent_reasoning_summaries",
    "connectors",
    "content_item_kinds",
    "context_management",
    "current_time_reminder",
    "cwd_relative_turn_diffs",
    "default_mode_request_user_input",
    "deferred_executor",
    "deferred_tool_world_state",
    "elevated_windows_sandbox",
    "enable_experimental_windows_sandbox",
    "enable_fanout",
    "enable_mcp_apps",
    "enable_request_compression",
    "exec_permission_approvals",
    "executed_tool_call_metadata",
    "executor_capability_discovery",
    "experimental_use_unified_exec_tool",
    "experimental_windows_sandbox",
    "external_agent_memory_import",
    "external_migration",
    "fast_mode",
    "goals",
    "guardian_approval",
    "guardian_enhanced_node_repl_transcripts",
    "guardian_ext",
    "guardian_node_repl_transcript_images",
    "guardian_reuse_parent_compaction",
    "guardianv2",
    "hooks",
    "image_detail_original",
    "image_generation",
    "image_resize_notice",
    "imagegenext",
    "in_app_browser",
    "in_app_chat",
    "in_app_dictation",
    "in_app_local_automation",
    "in_app_updates",
    "item_ids",
    "js_repl",
    "js_repl_tools_only",
    "local_thread_store_compression",
    "local_thread_store_shared_compression",
    "mcp_2026_07_28",
    "mcp_oauth_refresh_coordination",
    "memories",
    "memory_tool",
    "mentions_v2",
    "multi_agent",
    "multi_agent_mode",
    "multi_agent_v2",
    "network_proxy",
    "non_prefixed_mcp_tool_names",
    "omit_app_server_notification_media",
    "personality",
    "plugin_hooks",
    "plugin_sharing",
    "plugins",
    "powershell_shell_version",
    "prevent_idle_sleep",
    "psp",
    "realtime_conversation",
    "recommended_plugins",
    "remote_compaction_v2",
    "remote_control",
    "remote_models",
    "remote_plugin",
    "request_permissions",
    "request_permissions_tool",
    "request_rule",
    "resize_all_images",
    "respect_system_proxy",
    "responses_websockets",
    "responses_websockets_v2",
    "retain_client_developer_messages",
    "rollout_budget",
    "runtime_metrics",
    "search_tool",
    "secret_auth_storage",
    "send_async_message",
    "shell_snapshot",
    "shell_snapshot_v2",
    "shell_tool",
    "shell_zsh_fork",
    "skill_env_var_dependency_prompt",
    "skill_mcp_dependency_install",
    "skill_search",
    "skip_host_skill_discovery",
    "sleep_tool",
    "sqlite",
    "standalone_web_search",
    "steer",
    "step_model_switching",
    "telepathy",
    "terminal_resize_reflow",
    "terminal_visualization_instructions",
    "token_budget",
    "tool_call_mcp_elicitation",
    "tool_search",
    "tool_search_always_defer_mcp_tools",
    "tool_suggest",
    "transcript_v2",
    "tui_app_server",
    "unavailable_dummy_tools",
    "unbounded_connection_retries",
    "undo",
    "unified_exec",
    "unified_exec_zsh_fork",
    "unified_image_budget",
    "use_agent_identity",
    "use_legacy_landlock",
    "use_linux_sandbox_bwrap",
    "view_image",
    "web_search",
    "web_search_cached",
    "web_search_request",
    "workspace_dependencies",
    "workspace_owner_usage_nudge",
    "write_stdin_approval",
];
const ORIGIN: &str = "https://chatgpt.com/backend-api/";
#[derive(Clone, Debug)]
pub struct IsolatedProfile {
    home: PathBuf,
    config_hash: String,
}
fn contents() -> String {
    let mut text = format!("model_provider = \"openai\"\nchatgpt_base_url = \"{ORIGIN}\"\ncli_auth_credentials_store = \"file\"\nforced_login_method = \"chatgpt\"\nweb_search = \"disabled\"\nnotify = []\napproval_policy = \"untrusted\"\nsandbox_mode = \"read-only\"\nproject_doc_max_bytes = 0\n[skills]\ninclude_instructions = false\n[skills.bundled]\nenabled = false\n[features]\n");
    for flag in FLAGS {
        text.push_str(&format!("{flag} = {}\n", false));
    }
    text
}
/// All descendant mutations use bound directory handles, not re-resolved parents.
#[cfg(unix)]
fn open_private_directory(path: &Path) -> Result<fs::File, Error> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| Error::Unavailable)?;
    if !file.metadata().map_err(|_| Error::Unavailable)?.is_dir()
        || file
            .metadata()
            .map_err(|_| Error::Unavailable)?
            .permissions()
            .mode()
            & 0o077
            != 0
    {
        return Err(Error::PolicyChanged);
    }
    Ok(file)
}
#[cfg(unix)]
fn child_directory(parent: &fs::File, name: &str, allow_existing: bool) -> Result<fs::File, Error> {
    use std::os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::PermissionsExt,
    };
    let name = std::ffi::CString::new(name).map_err(|_| Error::InvalidPlan)?;
    // SAFETY: `parent` is an open directory fd and `name` a NUL-terminated C string, both
    // alive for the call.
    let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
    if result != 0
        && !(allow_existing && std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST))
    {
        return Err(Error::Unavailable);
    }
    // SAFETY: `parent` is an open directory fd and `name` a NUL-terminated C string, both
    // alive for the call; the flags take no mode argument.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY
                | libc::O_DIRECTORY
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(Error::Unavailable);
    }
    // SAFETY: `fd` was just returned open by `openat` and nothing else owns it.
    let file = unsafe { fs::File::from_raw_fd(fd) };
    if file
        .metadata()
        .map_err(|_| Error::Unavailable)?
        .permissions()
        .mode()
        & 0o077
        != 0
    {
        return Err(Error::PolicyChanged);
    }
    Ok(file)
}
#[cfg(unix)]
fn write_new_file(parent: &fs::File, name: &str, bytes: &[u8]) -> Result<(), Error> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = std::ffi::CString::new(name).map_err(|_| Error::InvalidPlan)?;
    // SAFETY: `parent` is an open directory fd and `name` a NUL-terminated C string, both
    // alive for the call; `O_CREAT` is given its mode argument.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_WRONLY
                | libc::O_CREAT
                | libc::O_EXCL
                | libc::O_NOFOLLOW
                | libc::O_NONBLOCK
                | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(Error::Unavailable);
    }
    // SAFETY: `fd` was just returned open by `openat` and nothing else owns it.
    let mut file = unsafe { fs::File::from_raw_fd(fd) };
    if !file.metadata().map_err(|_| Error::Unavailable)?.is_file() {
        return Err(Error::PolicyChanged);
    }
    file.write_all(bytes).map_err(|_| Error::Unavailable)?;
    Ok(())
}
impl IsolatedProfile {
    /// Native setup chooses a NEW app-owned path; refuses existing directories.
    /// No auth material is read or copied. User must separately log in to this profile.
    pub fn create(home: &Path) -> Result<Self, Error> {
        if !home.is_absolute() {
            return Err(Error::InvalidPlan);
        }
        let parent = home.parent().ok_or(Error::InvalidPlan)?;
        if fs::canonicalize(parent).map_err(|_| Error::Unavailable)? != parent {
            return Err(Error::InvalidPlan);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(home)
                .map_err(|_| Error::Unavailable)?;
            let directory = open_private_directory(home)?;
            write_new_file(&directory, "config.toml", contents().as_bytes())?;
        }
        #[cfg(not(unix))]
        {
            return Err(Error::Unavailable);
        }
        let profile = Self {
            home: home.into(),
            config_hash: hex(contents().as_bytes()),
        };
        profile.verify()?;
        Ok(profile)
    }
    /// Install only the exact independently reviewed self-contained SKILL.md bytes.
    /// Supporting scripts/assets are intentionally not copied or made available.
    pub fn install_reviewed_skill(
        &self,
        name: &str,
        source: &Path,
        expected_sha256: &str,
    ) -> Result<PathBuf, Error> {
        let file = open_regular(source, 256 * 1024)?;
        let mut bytes = zeroize::Zeroizing::new(Vec::new());
        file.take(256 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Unavailable)?;
        self.install_reviewed_bytes(name, &bytes, expected_sha256)
    }
    /// Install the exact frozen preview bytes; never re-read a mutable source path.
    pub fn install_reviewed_bytes(
        &self,
        name: &str,
        bytes: &[u8],
        expected_sha256: &str,
    ) -> Result<PathBuf, Error> {
        self.verify()?;
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(Error::InvalidPlan);
        }
        if bytes.is_empty() || bytes.len() > 256 * 1024 || hex(bytes) != expected_sha256 {
            return Err(Error::CapabilityChanged);
        }
        #[cfg(unix)]
        {
            let home = open_private_directory(&self.home)?;
            let skills = child_directory(&home, "skills", true)?;
            let target = child_directory(&skills, name, false)?;
            write_new_file(&target, "SKILL.md", bytes)?;
            Ok(self.home.join("skills").join(name).join("SKILL.md"))
        }
        #[cfg(not(unix))]
        {
            Err(Error::Unavailable)
        }
    }
    pub fn reopen(home: &Path) -> Result<Self, Error> {
        if !home.is_absolute() {
            return Err(Error::InvalidPlan);
        }
        let profile = Self {
            home: home.into(),
            config_hash: hex(contents().as_bytes()),
        };
        profile.verify()?;
        Ok(profile)
    }
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn config_hash(&self) -> &str {
        &self.config_hash
    }
    pub fn verify(&self) -> Result<(), Error> {
        if fs::canonicalize(&self.home).map_err(|_| Error::Unavailable)? != self.home
            || fs::canonicalize(self.home.join("config.toml")).map_err(|_| Error::Unavailable)?
                != self.home.join("config.toml")
            || file_hash(&self.home.join("config.toml"), 64 * 1024)? != self.config_hash
        {
            return Err(Error::PolicyChanged);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(&self.home)
                .map_err(|_| Error::Unavailable)?
                .permissions()
                .mode()
                & 0o077
                != 0
            {
                return Err(Error::PolicyChanged);
            }
        }
        if let Ok(metadata) = fs::symlink_metadata(self.home.join("auth.json")) {
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(Error::PolicyChanged);
            }
        }
        // Environment injection and runtime hooks cannot be introduced in the profile.
        for file in [".env", "hooks.json", "requirements.toml"] {
            if fs::symlink_metadata(self.home.join(file)).is_ok() {
                return Err(Error::PolicyChanged);
            }
        }
        Ok(())
    }
    /// Construct only; caller must enforce pinned executable hash and cancellation.
    /// Replaces environment inheritance, never executes here, never starts a login.
    pub fn command(&self, executable: &Path) -> Result<Command, Error> {
        self.verify()?;
        if !executable.is_absolute() {
            return Err(Error::InvalidPlan);
        }
        let mut command = Command::new(executable);
        command
            .env_clear()
            .env("CODEX_HOME", &self.home)
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin");
        if let Some(home) = std::env::var_os("HOME") {
            command.env("HOME", home);
        }
        // Highest-precedence feature gates apply BEFORE config/read or skill discovery.
        for flag in FLAGS {
            command.args(["-c", &format!("features.{flag}={}", false)]);
        }
        for setting in [
            "model_provider=\"openai\"",
            "chatgpt_base_url=\"https://chatgpt.com/backend-api/\"",
            "cli_auth_credentials_store=\"file\"",
            "forced_login_method=\"chatgpt\"",
            "approval_policy=\"untrusted\"",
            "sandbox_mode=\"read-only\"",
        ]
        .iter()
        .chain(CONTENT_SETTINGS)
        {
            command.args(["-c", setting]);
        }
        command
            .args(["app-server", "--stdio", "--strict-config"])
            .current_dir(&self.home);
        Ok(command)
    }
    /// Hash verified effective config for exact native admission binding.
    /// Absent feature controls are NOT equivalent to false.
    pub fn bind_effective_config(&self, response: &Value) -> Result<String, Error> {
        self.verify()?;
        let c = response
            .get("config")
            .and_then(Value::as_object)
            .ok_or(Error::PolicyChanged)?;
        let features = c
            .get("features")
            .and_then(Value::as_object)
            .ok_or(Error::PolicyChanged)?;
        if features.len() != FLAGS.len() {
            return Err(Error::PolicyChanged);
        }
        for flag in FLAGS {
            if features.get(*flag) != Some(&Value::Bool(false)) {
                return Err(Error::PolicyChanged);
            }
        }
        for field in [
            "mcp_servers",
            "plugins",
            "model_providers",
            "hooks",
            "profiles",
            "otel",
            "orchestrator",
            "apps",
            "tools",
        ] {
            if let Some(value) = c.get(field) {
                if !value.is_null() && !value.as_object().is_some_and(|m| m.is_empty()) {
                    return Err(Error::PolicyChanged);
                }
            }
        }
        for field in ["notify"] {
            if !c
                .get(field)
                .and_then(Value::as_array)
                .is_some_and(|a| a.is_empty())
            {
                return Err(Error::PolicyChanged);
            }
        }
        for field in [
            "openai_base_url",
            "profile",
            "model_catalog_json",
            "model_instructions_file",
            "experimental_compact_prompt_file",
            "instructions",
            "developer_instructions",
            "compact_prompt",
        ] {
            if c.get(field).is_some_and(|v| !v.is_null()) {
                return Err(Error::PolicyChanged);
            }
        }
        for (field, expected) in [
            ("model_provider", "openai"),
            ("chatgpt_base_url", ORIGIN),
            ("cli_auth_credentials_store", "file"),
            ("forced_login_method", "chatgpt"),
            ("web_search", "disabled"),
            ("approval_policy", "untrusted"),
            ("sandbox_mode", "read-only"),
        ] {
            if c.get(field).and_then(Value::as_str) != Some(expected) {
                return Err(Error::PolicyChanged);
            }
        }
        if c.get("skills").and_then(|v| v.get("include_instructions")) != Some(&Value::Bool(false))
            || c.get("skills")
                .and_then(|v| v.get("bundled"))
                .and_then(|v| v.get("enabled"))
                != Some(&Value::Bool(false))
        {
            return Err(Error::PolicyChanged);
        }
        if c.get("project_doc_max_bytes").and_then(Value::as_u64) != Some(0) {
            return Err(Error::PolicyChanged);
        }
        Ok(hex(
            serde_json::to_vec(response).map_err(|_| Error::Protocol)?
        ))
    }
    pub fn require_empty_mcp_inventory(response: &Value) -> Result<(), Error> {
        if response["data"].as_array().is_none_or(|a| !a.is_empty())
            || !response["nextCursor"].is_null()
        {
            return Err(Error::PolicyChanged);
        }
        Ok(())
    }
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;
    fn profile() -> (tempfile::TempDir, IsolatedProfile) {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let p = IsolatedProfile::create(&root.join("isolated")).unwrap();
        (dir, p)
    }
    pub(crate) fn effective() -> Value {
        let mut v = json!({"config":{"features":{},"model_provider":"openai","chatgpt_base_url":ORIGIN,
            "cli_auth_credentials_store":"file","forced_login_method":"chatgpt","web_search":"disabled",
            "notify":[],"approval_policy":"untrusted","sandbox_mode":"read-only","project_doc_max_bytes":0,"skills":{"include_instructions":false,"bundled":{"enabled":false}}}});
        for flag in FLAGS {
            v["config"]["features"][*flag] = json!(false);
        }
        v
    }
    #[test]
    fn rejects_overwrite_and_config_mutation() {
        let (_dir, p) = profile();
        assert!(IsolatedProfile::create(p.home()).is_err());
        assert!(IsolatedProfile::reopen(p.home()).is_ok());
        fs::write(p.home.join("config.toml"), "notify = [\"unsafe\"]").unwrap();
        assert!(p.verify().is_err());
    }
    #[test]
    fn clears_ambient_credentials_and_proxies_without_spawning() {
        let (_dir, p) = profile();
        let cmd = p.command(Path::new("/bin/false")).unwrap();
        let env: Vec<_> = cmd.get_envs().collect();
        assert!(env
            .iter()
            .all(|(k, _)| ["CODEX_HOME", "HOME", "PATH"].iter().any(|name| k == name)));
        assert_eq!(cmd.get_current_dir(), Some(p.home()));
        assert!(cmd.get_args().any(|v| v == "features.hooks=false"));
    }
    #[cfg(unix)]
    #[test]
    fn rejects_linked_auth_without_reading_credentials() {
        let (dir, p) = profile();
        let target = dir.path().join("unread-auth");
        std::os::unix::fs::symlink(target, p.home().join("auth.json")).unwrap();
        assert!(p.verify().is_err());
    }
    #[test]
    fn copies_only_exact_reviewed_skill_and_rejects_bad_hash() {
        let (dir, p) = profile();
        let source = dir.path().join("source.md");
        fs::write(&source, "synthetic self-contained skill").unwrap();
        assert!(p
            .install_reviewed_skill("fixture", &source, &"0".repeat(64))
            .is_err());
        let hash = hex(b"synthetic self-contained skill");
        let installed = p.install_reviewed_skill("fixture", &source, &hash).unwrap();
        assert_eq!(
            fs::read(installed).unwrap(),
            b"synthetic self-contained skill"
        );
        assert!(p.install_reviewed_skill("fixture", &source, &hash).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn guarded_reads_reject_fifo_and_symlink_without_waiting() {
        use std::os::unix::ffi::OsStrExt;
        let (dir, p) = profile();
        let fifo = dir.path().join("fifo");
        let c_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is a NUL-terminated C string alive for the call.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            for path in [fifo, link] {
                assert!(file_hash(&path, 1024).is_err());
                assert!(p
                    .install_reviewed_skill("fixture", &path, &"0".repeat(64))
                    .is_err());
            }
            tx.send(()).unwrap();
        });
        rx.recv_timeout(std::time::Duration::from_secs(1))
            .expect("A special-file read blocked");
        worker.join().unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn frozen_bytes_are_exact_private_and_never_overwrite_links() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, p) = profile();
        let bytes = b"frozen reviewed skill";
        assert!(p
            .install_reviewed_bytes("fixture", bytes, &"0".repeat(64))
            .is_err());
        assert!(!p.home().join("skills").exists());
        let installed = p
            .install_reviewed_bytes("fixture", bytes, &hex(bytes))
            .unwrap();
        assert_eq!(fs::read(&installed).unwrap(), bytes);
        for path in [
            p.home().to_path_buf(),
            p.home().join("skills"),
            installed.parent().unwrap().to_path_buf(),
        ] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        for path in [p.home().join("config.toml"), installed.clone()] {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(p
            .install_reviewed_bytes("fixture", bytes, &hex(bytes))
            .is_err());
        let outside = dir.path().join("outside");
        fs::write(&outside, b"untouched").unwrap();
        fs::remove_file(&installed).unwrap();
        std::os::unix::fs::symlink(&outside, &installed).unwrap();
        let directory = open_private_directory(installed.parent().unwrap()).unwrap();
        assert!(write_new_file(&directory, "SKILL.md", bytes).is_err());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        assert!(fs::symlink_metadata(&installed)
            .unwrap()
            .file_type()
            .is_symlink());
    }
    #[cfg(unix)]
    #[test]
    fn linked_skill_parent_is_rejected_without_external_write() {
        let (dir, p) = profile();
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, p.home().join("skills")).unwrap();
        let bytes = b"reviewed skill";
        assert!(p
            .install_reviewed_bytes("fixture", bytes, &hex(bytes))
            .is_err());
        assert!(fs::read_dir(outside).unwrap().next().is_none());
    }
    #[test]
    fn effective_policy_requires_explicit_controls_and_origin() {
        let (_dir, p) = profile();
        assert!(p.bind_effective_config(&effective()).is_ok());
        for (field, value) in [
            ("mcp_servers", json!({"remote":{}})),
            ("plugins", json!({"x":{}})),
            ("notify", json!(["unsafe"])),
            ("chatgpt_base_url", json!("https://example.invalid")),
            ("hooks", json!({"SessionStart":[{}]})),
        ] {
            let mut v = effective();
            v["config"][field] = value;
            assert!(p.bind_effective_config(&v).is_err(), "{field}");
        }
        let mut v = effective();
        v["config"]["features"]
            .as_object_mut()
            .unwrap()
            .remove("hooks");
        assert!(p.bind_effective_config(&v).is_err());
        let mut v = effective();
        v["config"]["features"]["apps"] = json!(true);
        assert!(p.bind_effective_config(&v).is_err());
        assert!(IsolatedProfile::require_empty_mcp_inventory(
            &json!({"data":[],"nextCursor":null})
        )
        .is_ok());
        assert!(IsolatedProfile::require_empty_mcp_inventory(&json!({"data":[{}]})).is_err());
    }
}
