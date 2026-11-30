# Command-line tool routes

Jargon can use an AI command-line tool the user installed and signed in to.
It starts the vendor's own binary non-interactively and reads the final
message; the binary authenticates with its own login, API key or configured
provider. Jargon never reads, copies or forwards a tool's credential files.

Code: `apps/desktop/src-tauri/src/local_cli.rs` (the `ADAPTERS` table, one row
per tool) and `local_cli/warm.rs` (the warm Claude Code process). What each
route sends and how it is chosen is in [providers](../providers.md#a-command-line-tool-you-installed).

## Adapter fields

Each row of `ADAPTERS` states:

- the program name and extra install folders to search;
- the print-mode arguments placed before the model and prompt;
- the model flag, if the tool has one;
- how the prompt is handed over: stdin, stdin with a trailing `-`, a private
  0600 file named after a flag, or a final argument;
- how the reply is read: Claude Code JSON (`result`, `is_error`), generic JSON
  (`result` or `response`, from one object, an array of events or JSON lines),
  plain text with ANSI codes removed, or a last-message file;
- how to ask whether the tool is signed in without a model call, if it can be
  asked;
- the sign-in command shown to the user;
- whether tool use is `disabled`, `read-only` or `not enforced` (`Tools`);
- whether the arguments include the tool's documented option for saving no
  transcript of the request (`no_transcript`);
- whether a warm process is kept, and whether the tool is slow for hotkeys;
- extra `-c` overrides added after the arguments (only Codex has any);
- environment variables set for every run (only Claude Code has any).

The Providers page shows `tools` and `no_transcript` for each tool
(`cliSafety` in `src/cliProviders.ts`).

Replies wrapped in a Markdown code fence are unwrapped before validation.

## Per tool

**Claude Code (`claude`).** `-p --output-format json --tools ""
--system-prompt <text> --no-session-persistence --disable-slash-commands
--strict-mcp-config --setting-sources ""`, prompt on stdin, `--model` for a
model. Tools disabled; no transcript kept. `--tools ""` disables every tool;
`--setting-sources ""` loads no user, project or local settings, so their hooks
and plugins do not run, while sign-in (not a setting) still works. Each run
sets `DISABLE_AUTOUPDATER=1` and `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`.
Sign-in is probed with `claude auth status`, which prints
`{"loggedIn": bool}`, but the route is offered whenever the binary runs,
because an API key or third-party provider configured in Claude Code is as
valid as a subscription login. Jargon never passes `--bare`: Claude Code's
documentation says bare mode does not use the subscription login. Docs:
<https://code.claude.com/docs/en/headless>.

**Codex (`codex`).** `exec --sandbox read-only --skip-git-repo-check
--ephemeral --ignore-rules --ignore-user-config -c model_reasoning_effort=low
--color never`, prompt on stdin selected by a trailing `-`, reply read from the
`--output-last-message` file, `-m` for a model, sign-in probed with
`codex login status`. Tools disabled; no transcript kept (`--ephemeral`).
`--ignore-user-config` does not cover plugins, skills, MCP servers or feature
tools, so `codex_isolation` adds `-c` overrides shared with the Codex skill
destination (`FLAGS` and `CONTENT_SETTINGS` in
`src-tauri/src/invocation_codex/isolated_profile.rs`): every listed feature flag set to
false, `web_search="disabled"`, `notify=[]`, `project_doc_max_bytes=0`,
`skills.include_instructions=false`, `skills.bundled.enabled=false` and
`mcp_servers={}`. Run this way and asked to print a file in its folder, Codex
ran no command or tool, which is why its tool use is recorded as disabled.

**Grok (`grok`).** `--reasoning-effort low --no-subagents --no-memory
--disable-web-search --permission-mode plan --no-leader`, prompt in a private
`--prompt-file`, plain-text reply, `-m` for a model. Read-only (plan mode);
`--no-leader` keeps the request in its own process. No status command. Docs:
<https://docs.x.ai/build/cli/headless-scripting>.

**Antigravity (`agy`).** `--output-format json --effort low --mode plan
--sandbox`, prompt as the `-p` value, JSON reply with `status` and `response`,
`--model` for a model. Read-only (plan mode with a sandboxed terminal).
`--disable-slash-commands` is not passed because it turns plan mode off. Marked
slow for hotkeys. Docs: <https://antigravity.google/docs/cli/headless>.

**Gemini CLI (`gemini`).** `--output-format json`, prompt on stdin (piped input
runs headless), JSON reply with `response` and an optional `error`, `-m` for a
model. Tool use not enforced. Docs: <https://geminicli.com/docs/cli/headless>.

**Cursor CLI (`cursor-agent`).** `-p --output-format json --mode ask`, prompt
as the final positional argument, `--model` for a model. `--mode ask` is the
documented read-only mode. Cursor also installs the binary as `agent`; Jargon
only looks for `cursor-agent`, because a bare `agent` can be another tool's
alias. Docs: <https://cursor.com/docs/cli/headless>.

**OpenCode (`opencode`).** `run`, prompt as the final argument, plain-text
reply, `-m provider/model`. Tool use not enforced. OpenCode reaches whatever
models the user configured in it. Docs: <https://opencode.ai/docs/cli/>.

**GitHub Copilot CLI (`copilot`).** `-s --no-ask-user`, prompt on stdin,
plain-text reply, `--model` for a model. Tool use not enforced; no
`--allow-tool` flags are passed, so tool use that needs permission is not
approved. Docs:
<https://docs.github.com/en/copilot/how-tos/copilot-cli/install-copilot-cli>.

**Qwen Code (`qwen`).** `--output-format json --approval-mode plan`, prompt on
stdin, `-m` for a model. `plan` is the documented read-only approval mode; the
reply may be an array of events, and the last `result` event is used. Docs:
<https://github.com/QwenLM/qwen-code>.

**Kimi Code (`kimi`).** `--output-format text`, prompt as the `-p` value,
`-m` for a model. Tool use not enforced. `kimi login` is a browser device-code
flow, so Jargon only shows it and never runs it. Docs:
<https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-command>.

Only Claude Code and Codex have `no_transcript` set; every other tool may keep
a record of each request under its own settings.

## Limits common to every tool

- Each run is started in a process group of its own, with the tool's own folder
  first on `PATH`. No tool has a per-request timeout flag Jargon relies on;
  Jargon kills the whole process group after 90 seconds or on cancel.
- Status probes (location, `--version`, sign-in) are cached for 30 seconds, or
  2 seconds for a missing, broken or signed-out tool, and re-run early when the
  binary changes. **Check again** probes immediately.
- A failure shows the tool's own error text, or its usage-limit text as a rate
  limit, including in the notice after a hotkey rewrite.
- A prompt passed as an argument is visible to the same user's `ps` while the
  call runs and is refused above 100 KiB. Antigravity, Cursor, OpenCode and Kimi
  take the prompt this way because they document no stdin or file input.
- Where tool use is not `disabled`, Jargon prefixes the prompt with "Do not run
  commands or use tools. Reply with only the requested text." and runs the tool
  in an empty scratch folder. Where it is `not enforced`, the tool's own
  configuration still decides what it may do.
- Every tool route is text-only, so Command with no readable text stops with
  "Please select a vision-capable model to use this capability."
- Each tool has its own hotkey-sending switch, off until the user turns it on.
- Using a subscription through a tool this way may fall outside the vendor's
  terms for third-party apps; the Providers page says so.

## Warm Claude Code process

While Claude Code is the selected route, one idle `claude` is kept running with
the same arguments and environment, except `--input-format stream-json --output-format
stream-json --verbose` in place of the JSON output format. A request is written
as one stream-JSON user message on stdin; the turn ends at the `result` event.

Each process answers exactly one request and is then killed, because print mode
has no documented way to clear context between turns; no dictation can appear
in another's context. A replacement is started in the background. The process
is also replaced when it is older than 20 minutes or the model setting changes,
restarted with a backoff of 1 to 60 seconds when it dies, and stopped when the
route changes (checked every 0.5 seconds) or Jargon quits. If no warm process is
ready, the request runs as an ordinary one-shot call.
