# Providers

Dictation never needs a provider: speech is recognised on the Mac by a downloaded
speech model, and the transcript is pasted without leaving the machine. A
provider is only used by the rewrite modes (Prompt, Command and Auto Prompt),
and only the one the user picks under **Providers › Rewrite with**. Prompt and
Command use that single model; Jargon never falls back to another provider or
model when the chosen one fails.

The code that backs each statement is named so it can be checked.

## When anything is sent

The rule shown on the Providers page (`sendingRule` in
`apps/desktop/src/providerPanel.ts`) is the rule the native code enforces:

- Dictation sends nothing.
- Prompt and Command send the dictated words, and Command also sends the screen
  text or screenshot the user allowed, to the selected provider.
- From a hotkey, a request goes out immediately only if the user turned on
  hotkey sending for that provider. Each provider, and each command-line tool,
  has its own switch (`AutoSend` in `crates/jargon-vault/src/preferences.rs`);
  every switch is off on a new install. With the switch off, the request is
  prepared and waits in Jargon until the user presses **Send**, after reviewing
  the exact request.
- Local routes (a downloaded model, Ollama, LM Studio) run on the Mac and need
  no sending permission.

What a request may contain is chosen per API-key provider under **Also share**
(`apps/desktop/src/DirectApiSettings.tsx`, `AnthropicPane.tsx`). The text
itself ("Your text") and the writing-style settings are always part of a
request once sharing is on; the user can add "Your phrases", "Selected text and
screen text", "Names of your connected apps" and "Screenshots of your focused
window". Consent is bound to the provider, origin, model and a revision number,
so changing any of them requires consent again
(`ConsentGrant` in `crates/jargon-direct-api/src/service.rs`).

A prepared request expires after five minutes and can be sent once. Requests to
remote providers follow no redirects, and the API-key and OpenRouter clients
also ignore proxy settings. A failed rewrite is not retried automatically; the
one exception is ChatGPT, where a request refused with HTTP 401 is repeated
once after the sign-in token is renewed. A request that failed after it left
the Mac may still have been billed.

A Prompt hotkey rewrite that has not finished within 45 seconds is abandoned
and the dictated text is pasted instead, with a short note on the pill
(`REWRITE_DEADLINE` in `src-tauri/src/runtime/composition.rs`). A Command whose
rewrite fails is kept in Jargon for review rather than pasted.

## Errors

Remote routes report a typed error code (`ErrorCode` in
`crates/jargon-direct-api`). The UI maps each code to one sentence in
`apps/desktop/src/providerErrors.ts`, for example `authentication`,
`quota_exhausted`, `rate_limited`, `timeout`, `consent_required`,
`expired_preview`, `model_mismatch`, `redirect_rejected` and
`keychain_locked_or_denied`. A code without a sentence is shown as itself.
Command-line tools report `CliError` (`src-tauri/src/local_cli.rs`): not found,
timed out, not signed in, cancelled, unreadable output, the tool's own error
text, or its usage-limit text (mapped to `rate_limited`). On every failure the
dictated Original is kept.

Every connected provider has **Test connection**, which sends one small fixed
request and shows the provider's answer or error.

## Local model (downloaded)

- **Needs:** an Apple Silicon Mac and one downloaded model. Nothing is selected
  or started automatically.
- **Sends:** nothing off the Mac. The model runs in a llama.cpp server process
  that Jargon starts under `sandbox-exec` and talks to over a private Unix
  socket.
- **Models:** six pinned GGUF models (`CATALOG` in
  `crates/jargon-bundled-rewrite/src/catalog.rs`): Qwen3 4B (marked
  recommended), Qwen2.5 1.5B, Granite 4.0 Micro, Phi-4 Mini, Mistral 7B and
  Qwen2.5 7B, all Q4_K_M, Apache-2.0 or MIT. The runtime is the llama.cpp
  `b11046` macOS arm64 release.
- **Download:** model files come from Hugging Face and the runtime from the
  llama.cpp GitHub releases, each pinned by URL, size and SHA-256. Redirects are
  followed only to an allowlist of HTTPS hosts (`allowed` in
  `crates/jargon-bundled-rewrite/src/install.rs`). A download is kept in
  `staging/<sha256>.part`; after a cancel, a dropped connection or a restart it
  resumes with an HTTP `Range` request (a server that ignores the range
  restarts the file). A completed file whose hash does not match is deleted. A
  partial download untouched for seven days is removed at startup.
- **Integrity:** the model and every runtime file are rehashed on each load.
- **Limits:** loading has a 60-second limit; a generation has a 30-second
  limit. The worker is stopped if macOS reports memory pressure or the
  combined memory of its processes passes 10 GiB.
- **Images:** none. Local models are treated as text-only.

## Local model server (Ollama, LM Studio)

- **Needs:** Ollama or LM Studio installed and running on the same Mac, with at
  least one model. Jargon looks for them at `http://127.0.0.1:11434` (Ollama)
  and `http://127.0.0.1:1234` (LM Studio). If the program is installed but
  stopped, the user can start it from the Providers page. Jargon never
  downloads a model for these servers; when one has none, the page shows the
  command to run (`ollama pull qwen2.5:3b` or `lms get qwen2.5-3b-instruct`).
- **Sends:** the request to the loopback server only. Accepted origins are
  `http://127.0.0.1`, `http://[::1]` and `http://localhost` (rewritten to
  `127.0.0.1`) with a port and nothing else: remote or LAN hosts, credentials,
  paths and query strings are refused
  (`crates/jargon-local-endpoint`). The client ignores proxy variables and
  follows no redirects.
- **Model:** the user picks one of the server's models.
- **Limits:** connection checks 10 seconds; a rewrite 30 seconds.
- **Images:** none.

## OpenAI API key

- **Needs:** an OpenAI API key, pasted by the user. It is stored in the macOS
  Keychain under the service `com.jargon.desktop.providers.openai` and never
  shown to the interface. Usage is billed to the user's OpenAI account.
- **Sends:** to `https://api.openai.com` (Responses API) with `store: false`,
  no tools, no streaming and no conversation state.
- **Model:** fixed at `gpt-6-luna` with reasoning effort `none`
  (`MODEL` in `crates/jargon-direct-api/src/lib.rs`). A reply from any other
  model, other than a dated snapshot of the same one, is rejected
  (`model_mismatch`).
- **Images:** yes while the selected model is exactly that pinned model.
- **Disconnect:** deletes the local Keychain item. It does not revoke the key
  at OpenAI.

## Anthropic API key

- **Needs:** an Anthropic API key, stored in the Keychain under
  `com.jargon.desktop.providers.anthropic`. Billed to the user's Anthropic
  account.
- **Sends:** to `https://api.anthropic.com` (Messages API,
  `anthropic-version: 2023-06-01`).
- **Model:** `claude-haiku-5-5` until the user picks another from their own
  account's model list (`GET /v1/models`, fetched only when asked). A pick is
  saved and kept.
- **Images:** decided by the model list's own `image_input` capability for the
  selected model; when the list does not say, the model is treated as
  text-only. The pinned default is documented as reading images.

## OpenRouter

- **Needs:** an OpenRouter key, either pasted or created through the browser:
  Jargon opens `https://openrouter.ai/auth` with a PKCE (S256) challenge and a
  callback on `localhost`, then exchanges the code at
  `https://openrouter.ai/api/v1/auth/keys` (`crates/jargon-openrouter/src/pkce.rs`).
  The flow expires after five minutes. The key is stored under
  `com.jargon.desktop.providers.openrouter`. Billed through OpenRouter.
- **Sends:** to `https://openrouter.ai`, routed to OpenAI only:
  `only: ["openai"]`, `allow_fallbacks: false`, `require_parameters: true`,
  `data_collection: "deny"`. Before each send Jargon checks OpenRouter's public
  metadata for the route, and a reply whose processor is not OpenAI is
  rejected.
- **Model:** fixed at `openai/gpt-6-luna`.
- **Images:** yes while that pinned model is selected.
- **Disconnect:** removes the local key only; the key stays valid on OpenRouter
  until the user deletes it there.

## Sign in with ChatGPT

- **Status:** experimental. OpenAI allows plan usage only for apps it has
  approved, and Jargon's approval is not confirmed, so sign-in can succeed
  while rewrite requests are refused. The Providers page says so.
- **Needs:** a ChatGPT account. Jargon runs OpenAI's browser sign-in for
  third-party apps (`https://auth.openai.com`) with PKCE and a loopback
  callback at `http://127.0.0.1:1455/auth/callback` (a random port if 1455 is
  taken), requests the scope `chatgpt.tokens.use.direct`, verifies the
  returned ID token against OpenAI's published keys, and stores the tokens in
  the Keychain under `com.jargon.desktop.providers.chatgpt`
  (`src-tauri/src/chatgpt.rs`).
- **Sends:** to `https://api.openai.com/v1/responses`, streamed.
- **Model:** signing in never selects a model. The user picks one from the
  account's catalog (`/v1/models`), which lists only entries the catalog marks
  for listing.
- **Limits:** a hotkey request has 25 seconds in total and 12 seconds to the
  first response bytes (`TOTAL_BUDGET`, `FIRST_EVENT_BUDGET` in
  `src-tauri/src/chatgpt/inference.rs`). A plan usage limit is reported as
  "ChatGPT usage limit reached." with a link to manage usage; a revoked or
  expired sign-in asks the user to sign in again.
- **Images:** decided by the catalog's `input_modalities` for the selected
  model; an approval given for text only does not cover screenshots.

## A command-line tool you installed

Listed under **Opt-in: a tool you installed** and titled "Your own CLI". Jargon
runs a vendor's command-line AI tool that the user installed and signed in to
themselves. It never reads, copies or forwards the tool's credentials; the tool
authenticates with its own login, API key or configured provider. Using a
subscription through a third-party app may fall outside the vendor's terms;
check them before choosing a CLI route. Anthropic's terms say a product that
runs Claude Code requires its maker to accept Anthropic's Commercial Terms.

**Finding the tool.** Jargon asks a login shell (`/bin/zsh -lc 'command -v
<tool>'`), then checks common install folders (Homebrew, `~/.local/bin`,
npm, bun, Volta and nvm folders, plus each tool's own folder). The **status**
line reports the version (`--version`) and, where the tool has a status
command, whether it is signed in.

**Choosing it.** A tool can be chosen once it is installed and answers
`--version`. If its status command reports it signed out, it cannot be chosen;
if there is no status command, the first request reports any sign-in problem.
Claude Code is never blocked on status, because any of its sign-in methods is
valid. Status
probes are cached for 30 seconds (2 seconds for a missing, broken or signed-out
tool) and re-run early when the binary changes; **Check again** on the
Providers page probes immediately. The first-run rewrite step offers one tile
for whichever command-line tools are installed and shows the chosen tool's own
sign-in command.

**Running it.** Each request starts the tool non-interactively in a scratch
folder under `$TMPDIR` (`jargon-local-cli`) that holds only Jargon's temporary
prompt and reply files, in a process group of its own, with the
tool's own folder first on `PATH`. Jargon waits up to 90 seconds
(`RUN_TIMEOUT_SECS`) and kills the whole process group on timeout or cancel.
Output is capped at 1 MiB and the prompt at 256 KiB. For every tool whose tool
use is not disabled, the prompt starts with "Do not run commands or use tools.
Reply with only the requested text." The prompt reaches the tool on stdin, in a
private file (mode 0600, deleted after the call; leftovers from a crash are
deleted at the next launch), or, for tools with no documented stdin or file
input, as a command-line argument. An argument is visible to the same user's
`ps` while the call runs, and is refused above 100 KiB. The request preview
names the program, the prompt channel and whether tool use is disabled,
read-only or not enforced.

**Errors.** When a tool fails, Jargon shows the tool's own error text (or its
usage-limit message, reported as a rate limit) rather than a generic message,
including in the notice after a hotkey rewrite. A tool that reports it is
signed out is treated as a sign-in failure. Other failures are: not found, no
answer within 90 seconds, cancelled, or a reply Jargon cannot read.

**Model.** Optional, typed by the user per tool and passed with that tool's
model flag. Names must start with a letter or digit and use only letters,
digits and `. _ : / @ + - [ ]`. For Claude Code the picker suggests `sonnet`,
`opus` and `haiku`. With no model set, the tool's own default is used.

**Images.** None; every command-line route is text-only.

**Tools** (`ADAPTERS` in `src-tauri/src/local_cli.rs`). "Tool use" and
"Transcript" are the adapter's `tools` and `no_transcript` fields, which the
Providers page shows for each tool as "Tools turned off", "Read-only mode" or
"Tools only asked not to run", and "keeps no transcript" or "may keep a
transcript of each request on disk".

| Tool               | Program        | Arguments Jargon passes                                                                                                                                                         | Prompt          | Tool use     | Transcript  |
| ------------------ | -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------- | ------------ | ----------- |
| Claude Code        | `claude`       | `-p --output-format json --tools "" --system-prompt <text> --no-session-persistence --disable-slash-commands --strict-mcp-config --setting-sources ""`                          | stdin           | disabled     | none kept   |
| Codex              | `codex`        | `exec --sandbox read-only --skip-git-repo-check --ephemeral --ignore-rules --ignore-user-config -c model_reasoning_effort=low --color never`, plus the isolation settings below | stdin (`-`)     | disabled     | none kept   |
| Grok               | `grok`         | `--reasoning-effort low --no-subagents --no-memory --disable-web-search --permission-mode plan --no-leader`                                                                     | `--prompt-file` | read-only    | may be kept |
| Antigravity        | `agy`          | `--output-format json --effort low --mode plan --sandbox`                                                                                                                       | `-p` argument   | read-only    | may be kept |
| Gemini CLI         | `gemini`       | `--output-format json`                                                                                                                                                          | stdin           | not enforced | may be kept |
| Cursor CLI         | `cursor-agent` | `-p --output-format json --mode ask`                                                                                                                                            | argument        | read-only    | may be kept |
| OpenCode           | `opencode`     | `run`                                                                                                                                                                           | argument        | not enforced | may be kept |
| GitHub Copilot CLI | `copilot`      | `-s --no-ask-user`                                                                                                                                                              | stdin           | not enforced | may be kept |
| Qwen Code          | `qwen`         | `--output-format json --approval-mode plan`                                                                                                                                     | stdin           | read-only    | may be kept |
| Kimi Code          | `kimi`         | `--output-format text`                                                                                                                                                          | `-p` argument   | not enforced | may be kept |

"Read-only" means the tool runs in its documented read-only, ask or plan mode.
"Not enforced" means Jargon only asks for text in the prompt and runs the tool
in that scratch folder; the tool's own configuration decides what it may
do. "None kept" means the arguments include the tool's documented option for
not saving the session (`--no-session-persistence` for Claude Code,
`--ephemeral` for Codex). For the other tools, whether a record of each request
is kept is decided by the tool's own settings, not by Jargon.

**Claude Code.** `--tools ""` turns off every tool, `--strict-mcp-config` with
no MCP configuration loads no MCP servers, and `--disable-slash-commands` turns
off slash commands. `--setting-sources ""` loads none of the user,
project or local settings files, so their hooks and plugins do not run on a
dictation; signing in is not a setting, so the user's login still works. Every
run also sets `DISABLE_AUTOUPDATER=1` and
`CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`, so Claude Code does not update
itself mid-request or send traffic a rewrite does not need.

**Codex.** `--ignore-user-config` skips the user's `config.toml` (sign-in still
comes from the user's Codex home), `--sandbox read-only` keeps the read-only
sandbox, and `--ephemeral` saves no session. Because that does not cover
plugins, skills, MCP servers and feature tools, Jargon adds `-c` overrides
(`codex_isolation` in `local_cli.rs`), the same set the Codex skill destination
uses (`FLAGS` and `CONTENT_SETTINGS` in `src-tauri/src/invocation_codex/isolated_profile.rs`):

- `features.<name>=false` for each of the 144 Codex feature flags in that list;
- `web_search="disabled"`, `notify=[]` (no notification program),
  `project_doc_max_bytes=0` (no project instruction files),
  `skills.include_instructions=false` and `skills.bundled.enabled=false` (no
  skills);
- `mcp_servers={}` (no MCP servers).

The reply is read from the file named by `--output-last-message`. Codex has no
flag that removes its tools. In this configuration (read-only sandbox, every
feature flag off, no MCP servers or skills) it ran no command or tool when
asked to read a file in its folder, so the Providers page marks it as having
tools off; the enforced limit is the read-only sandbox.

**Grok and Antigravity** run in plan mode. Grok's `--no-leader` keeps the
request in its own process rather than a shared one; Antigravity's `--sandbox`
sandboxes its terminal. Antigravity is marked "slow for hotkeys" on the
Providers page, the label for a one-word reply measured above five seconds
(`SLOW_MILLIS`).

**Claude Code warm process.** While Claude Code is the selected route, Jargon
keeps one idle `claude` process ready so a hotkey skips process start. It uses
the same arguments and environment as a one-shot run, with
`--input-format stream-json --output-format stream-json --verbose` in place of
`--output-format json`. Each process answers exactly one request and is then
killed, so no dictation is ever in the context of another. It is replaced after
20 minutes, when the model setting changes, or when it dies (with a 1 to 60
second backoff), and stopped when the route changes or Jargon quits
(`src-tauri/src/local_cli/warm.rs`).

ChatGPT plans can also connect through [Sign in with ChatGPT](#sign-in-with-chatgpt).

## Codex skill destination

Separate from rewriting, **General › More tools › Codex skill destination**
(marked "Optional · experimental") can hand a reviewed request to a Codex skill
(`src-tauri/src/invocation_codex.rs`, `invocation_codex/isolated_profile.rs`). It needs a
`codex` executable and a separate personal ChatGPT login made inside a private
Codex profile that Jargon creates; Jargon never copies an existing login. The
skill file is shown in full for review and copied into that profile only after
the user confirms it.

Jargon starts `codex app-server --stdio --strict-config` with an empty
environment except `CODEX_HOME` (the private profile), `HOME` and a fixed
`PATH`, every known Codex feature flag set to false, `sandbox_mode =
"read-only"`, `approval_policy = "untrusted"`, web search disabled and an
ephemeral thread. Any approval request from Codex beyond that is denied. A run
is a separate, one-time action that shows the request, account and model, and
it is limited to 120 seconds. Copy and Insert never run a skill.

## Speech models

Speech recognition is local and uses no provider. Models are listed in
`crates/jargon-speech/src/catalog.rs`: Parakeet V3 INT8 (recommended), Whisper
Small, Whisper Medium, Whisper Large Turbo and Whisper Large. They are
downloaded from this repository's `models-v1` GitHub release
(`https://github.com/Invictus2347/Jargon/releases/download/models-v1/`), and
redirects are followed only to GitHub's release download hosts. Each is
pinned by URL, size and SHA-256. Downloads resume the same way as rewrite
models (`staging/<sha256>.part`, HTTP `Range`), the hash is checked over the
complete file, and a failing file is deleted. A model the user downloads or
imports from the Models page is then selected and loaded, so the next dictation
uses it; selection and loading each rehash the files. A model can also be
imported from a local file, which must be the exact pinned artifact.

## Image input for Command

Whether the selected model reads images comes only from real metadata
(`vision_support` in `src-tauri/src/runtime/model_availability.rs`): the pinned
model of the OpenAI and OpenRouter routes, or the provider's own model list for
Anthropic and ChatGPT. Local models and command-line tools have no image path,
and an unknown answer counts as no.

The rule for when the Command shortcut attaches a screenshot, and how each such
request is marked, is in [privacy.md](privacy.md#command-and-screenshots);
the decision table is in
[design/model-capabilities-and-vision.md](design/model-capabilities-and-vision.md).
