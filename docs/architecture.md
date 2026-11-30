# Desktop architecture

This describes how the macOS app in `apps/desktop` is put together. It is a Tauri 2 application: a Rust
process that owns every device, file, credential and network effect, and a React interface in a webview
that renders what Rust tells it. Paths below are relative to `apps/desktop` unless they start with `docs/`
or `apps/`.

## The authority model

Rust is the only authority for anything with an effect:

- **Sessions.** Each dictation session has a `session_id`, a `generation` and a `revision_id`
  (`DictationKey` in `src-tauri/src/dictation.rs`). Background work reserves the current generation before
  it starts and rechecks it before publishing; a result whose generation is stale is dropped
  (`Runtime::reserve_maintenance` and its callers in `src-tauri/src/runtime.rs`). Original text is kept
  separately from every later revision.
- **Consent and permissions.** Context consent, screenshot sharing, provider consent and macOS permission
  state are held natively and checked again immediately before a request leaves the process. Switching
  rewrite route clears captured context, screenshots, replies and prepared previews
  (`Runtime::select_cli` and the other route switches in `src-tauri/src/runtime/remote.rs`).
- **Capture.** Microphone audio, selected text, focused-window text, OCR text and screenshots are captured
  natively and stay in Rust memory. The renderer never receives PCM or file paths and refers to captures
  by handle. The one exception is the reviewed screenshot preview, which fetches that image's PNG bytes
  by id, shows them and discards its copy; crops go back as geometry (`src-tauri/src/screenshot.rs`,
  `image_context.rs`, `src/ScreenshotPreviewPane.tsx`).
- **Insertion.** Pasting into another app goes through a single-use native approval
  (`src-tauri/src/commit.rs`) and a target captured when recording started (`crates/jargon-insertion`).
  Renderer values never count as proof of a target.
- **Privacy purge.** Sleep, screen lock, closing the window and quitting call one `purge` function
  (`src-tauri/src/main.rs`, `Runtime::purge` in `runtime.rs`) that hides the shell, cancels in-flight
  capture, recognition and provider requests, clears captured context and drafts, suspends history and
  clears in-memory registries. The sleep and lock notifications that trigger it are installed by
  `src-tauri/native/privacy.m`.

The interface sends intents (a command name plus a JSON payload) and renders the snapshots and events
Rust publishes back. It has no state of its own that can make a provider, permission or delivery look
successful.

```mermaid
flowchart LR
  subgraph App["jargon-desktop process"]
    UI["React UI (webview)"]
    IPC["Tauri commands<br/>(*_ipc, JSON payload)"]
    RT["Runtime, settings, history<br/>(Rust authority)"]
    Shell["Shell worker thread<br/>tray, hotkeys, recording pill"]
    ObjC["Objective-C<br/>src-tauri/native, jargon-insertion/native"]
    UI -- "intent" --> IPC --> RT
    RT -- "snapshots and events" --> UI
    Shell <--> RT
    RT --> ObjC
    Shell --> ObjC
  end
  RT --> Speech["speech worker<br/>(same binary, --jargon-speech-worker)"]
  RT --> Bundled["bundled rewrite worker<br/>(same binary) + sandboxed llama.cpp server"]
  RT --> CLI["user-installed CLI tools"]
  RT --> Net["HTTPS providers,<br/>loopback Ollama / LM Studio / llama.cpp"]
  RT --> Helper["jargon-update-helper<br/>(separate signed binary)"]
```

## Processes

- **The app.** `src-tauri/src/main.rs` is the entry point. Before Tauri starts it checks whether it was
  launched as a worker and, if so, runs that worker instead.
- **Speech worker.** Recognition runs in a child process launched from the same executable with
  `--jargon-speech-worker` (`crates/jargon-speech/src/worker.rs`). Audio goes over a pipe, never to disk.
  A native crash in a recognizer ends the child, not the app.
- **Bundled rewrite worker.** The offline rewrite models run in a child launched with
  `--jargon-bundled-rewrite-worker`, which supervises a llama.cpp server under `/usr/bin/sandbox-exec`
  (`crates/jargon-bundled-rewrite/src/worker.rs`).
- **Command-line tools.** The CLI routes run the vendor's own binary as a child process
  (`src-tauri/src/local_cli.rs`); Claude Code can keep one warm spare process (`src-tauri/src/local_cli/warm.rs`).
- **Update helper.** `src-tauri/src/bin/jargon-update-helper.rs` is a separate binary for the offline
  update transaction. `bun run bundle` builds it and stages it as an external binary
  (`scripts/bundle-native.mjs`, `src-tauri/bundle-helper.conf.json`). It has no IPC, network or user text.
- **Native code.** Objective-C in `src-tauri/native/*.m` (tray and shell, recording panel, key tap,
  screenshots, OCR, Services menu, file pickers, privacy notifications) and in
  `crates/jargon-insertion/native/*.m` (accessibility reads and paste). `src-tauri/src/native.rs` declares
  each native function once and wraps it in a safe Rust function. `src-tauri/build.rs` compiles the files
  and links the frameworks.

## `src-tauri` module map

The package `jargon-desktop` has a library target, `jargon_domain` (`src-tauri/src/lib.rs`), and the app
binary (`src-tauri/src/main.rs`). The library holds the pure, testable authorities and wire contracts; the
binary holds the modules that touch Tauri, devices and storage.

**Application and shell**

| Module                  | Purpose                                                                                                                                                                            |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `main.rs`               | Entry point, worker dispatch, privacy `purge`, the `jargon://` URL handler.                                                                                                        |
| `app_setup.rs`          | Builds the Tauri app: plugins, the list of IPC handlers, store startup order, shell.                                                                                               |
| `shell/`                | Tray menu (`menu.rs`), the shell worker loop (`worker.rs`, `worker/`), the key reducer (`reducer.rs`), shortcut registration (`bindings.rs`) and native callbacks (`platform.rs`). |
| `pill.rs`               | State machine for the recording pill. The pill itself is a native `NSPanel` in `native/shell.m`.                                                                                   |
| `keys.rs`               | Parses a stored shortcut into physical keys and modifiers.                                                                                                                         |
| `keytap.rs`, `chord.rs` | Shortcuts the Carbon hotkey API cannot express (modifier-only shortcuts, two-key chords, Fn), decided per key event from the native event tap.                                     |
| `shortcut_label.rs`     | Keyboard-layout-aware shortcut text; mirrors `src/shortcut.ts`.                                                                                                                    |
| `external.rs`           | Opt-in `jargon://dictation/{toggle,start,stop}` trigger.                                                                                                                           |
| `in_app.rs`             | Delivering dictation into Jargon's own window.                                                                                                                                     |

**Runtime** (`runtime.rs` and `runtime/`). `Runtime` owns the recorder, the speech service, the insertion
broker, every rewrite route and the active-route marker. Each file in `runtime/` is one feature's IPC
handler and orchestration:

| Area                            | Files                                                                                                                                                                                           |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Dictation, recognition, phrases | `runtime.rs`, `recognition.rs`, `phrases.rs`, `personalization.rs`, `profiles.rs`                                                                                                               |
| Rewrite and routes              | `composition.rs`, `remote.rs`, `route_persist.rs`, `direct.rs`, `anthropic.rs`, `router.rs`, `router_pkce.rs`, `api_connections.rs`, `bundled.rs`, `local_runtimes.rs`, `model_availability.rs` |
| Command and context             | `contextual.rs`, `command_vision.rs`, `context_source.rs`, `selection.rs`, `window_context.rs`, `screenshot.rs`, `ocr.rs`, `reply.rs`                                                           |
| Auto Prompt                     | `auto_prompt.rs` (Services entry), with the pure rules in `src-tauri/src/auto_prompt.rs`                                                                                                        |
| Delivery                        | `insertion.rs`                                                                                                                                                                                  |
| Other                           | `history.rs`, `diagnostics.rs`, `preparation.rs`, `invocation.rs`                                                                                                                               |

The API-key routes share one host: `api_connections.rs` holds the OpenAI direct and Anthropic
connection state and one handler per pane command, and `direct.rs` and `anthropic.rs` state only what
differs between those routes. `router.rs` runs OpenRouter's commands through the same change sequence.

**Providers outside `runtime/`.** `chatgpt.rs` and `chatgpt/inference.rs` (Sign in with ChatGPT and plan
inference), `local_cli.rs` (command-line tool routes). The HTTP adapters themselves are crates (below).

**Domain library** (`jargon_domain`). `dictation.rs` (dictation session authority), `session_entry.rs`
(which mode a session started in), `composition_contract.rs`, `composition_request.rs` and
`composition_guards.rs` (rewrite wire types and acceptance rules), `model_capabilities.rs` (model facts
used for gating, such as image input), `context_source.rs`, `selection_context.rs`, `window_context.rs`,
`image_context.rs`, `image_native.rs`, `screenshot.rs`, `ocr_context.rs`, `ocr_native.rs`,
`ocr_contract.rs` (context capture state), `reply.rs`, `output.rs` and `commit.rs` (output and single-use
delivery approval), `recognition_controls.rs`, `personalization.rs`, `style_profiles.rs`, `auto_prompt.rs`,
`history_contract.rs`, `diagnostics.rs`, `preparation.rs`, `invocation_*.rs` (the separately approved
Codex skill handoff), `update_recovery/` (signed offline update transaction) and `native.rs`.

**Context sources.** Selected text and focused-window text are one implementation in three layers,
each keeping the two kinds as distinct types so one kind's consent can never stand in for the other's:
`crates/jargon-insertion/src/context_source.rs` reads the text natively under its own consent and
source policy; `src-tauri/src/context_source.rs` holds the in-memory state bound to a session revision;
`src-tauri/src/runtime/context_source.rs` handles the IPC commands and events. In the interface,
`src/ContextSource.tsx` and `src/ContextPane.tsx` render both kinds.

**Storage and settings.** `settings.rs` is the encrypted settings facade over `jargon-vault`;
`history.rs` is the optional encrypted history; `library.rs` and `portability.rs` handle the personal
mapping library and its import/export; `capabilities.rs` is the capability registry. Update recovery
lives in `update_recovery_host.rs` and `update_recovery_driver.rs`. `privacy_diagnostics.rs` records
content-free purge traces.

## Workspace crates

`apps/desktop/Cargo.toml` is one Cargo workspace (`src-tauri`, `crates/*`, `eval/runner`) with one
`Cargo.lock`.

| Crate                                  | Purpose                                                                                                                 |
| -------------------------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| `jargon-capture`                       | Microphone capture with CPAL into a fixed ring; bounded to 120 seconds.                                                 |
| `jargon-speech`                        | Local speech models: catalog, verified download and import, the recognition worker process.                             |
| `jargon-mappings`                      | Personal mappings and code phrases: deterministic resolver, versioned storage, import/export.                           |
| `jargon-vault`                         | SQLCipher stores with a per-profile key in the macOS Keychain: preferences, documents, history.                         |
| `jargon-compose`                       | Builds the rewrite request (policy, role brief, data, result schema) and validates the model's JSON result. No network. |
| `jargon-local-endpoint`                | Loopback-only adapter for llama.cpp, Ollama and LM Studio.                                                              |
| `jargon-bundled-rewrite`               | Downloads, verifies and runs the bundled llama.cpp runtime and GGUF models in a sandboxed worker.                       |
| `jargon-direct-api`                    | One provider service for API-key routes; OpenAI Responses and Anthropic Messages protocols.                             |
| `jargon-openrouter`                    | OpenRouter route: browser PKCE key provisioning and route checks over the shared service.                               |
| `jargon-sync`                          | Cancellation token shared by the network routes, and the lock-poisoning policy.                                         |
| `jargon-insertion`                     | Target capture, paste delivery and accessibility reads (selection, window text, cursor surroundings).                   |
| `jargon-capabilities`                  | Registry of destination skills discovered from a project's `.agents/skills/*/SKILL.md`.                                 |
| `jargon-latency`                       | Content-free timing spans for development builds; compiled to no-ops in release builds.                                 |
| `eval/runner` (`jargon-semantic-eval`) | Runs the semantic evaluation corpus against a local model server.                                                       |

The crates do not depend on Tauri. Each crate's README, where present, describes its API and limits.

## Frontend

`src/` is React 18 and TypeScript, built by Vite.

- `src/main.tsx`, `src/App.tsx`, `src/useAppState.ts`: entry, window shell and the hook that subscribes to
  native snapshots.
- `src/pages/`: one file per settings page (General, Jargon (titled "Roles & library"), Code phrases,
  History, Models, Setup health, Advanced, About), `navigation.ts`, and `general/` with the sections of
  the General page. The Providers page is rendered from `App.tsx`.
- `src/*.tsx` at the top level: panes and components used by the pages (providers, models, first run,
  history, mappings, context, review).
- `src/features/`: `TestConnection.tsx` and `routeAssign.tsx`, shared by the provider panes.
- `src/motion/`: recording halo, processing indicator, revision transition and the reduced-motion policy.
- `src/generated/`: types generated from Rust (`contracts.ts`) and the development compiler types
  (`dry-run.ts`).
- `src/ipc.ts`: typed wrappers over Tauri `invoke`. The feature commands (`*_ipc`) take one argument,
  `payload`, a JSON string, sent through the shared `call` helper.
- `src/preview/`: a browser-only preview with a fake Tauri bridge, served by `bun run preview:ui`. It is
  absent from `bun run build`.

## IPC contracts

Types that cross the IPC boundary are defined in Rust and derive `ts_rs::TS` (TypeScript) and
`schemars::JsonSchema` (JSON Schema). `src-tauri/examples/export-contracts.rs` lists them and writes:

- `src/generated/contracts.ts`, one TypeScript declaration per type;
- `contracts/<Type>.schema.json`, one JSON Schema per type.

Commands, from `apps/desktop`:

```sh
bun run contracts:generate   # rewrite both outputs from Rust
bun run contracts:check      # fail if either output differs from what Rust would generate
bun run contracts:test-drift # prove the check fails on drift without rewriting the file
```

`contracts:check` runs the exporter with `--check`; any difference exits non-zero with "Generated contract
drift". `scripts/check-contract-drift.mjs` appends a line to `contracts.ts`, runs the check, asserts that it
fails and that the file was left as it was, then restores it. After changing an exported Rust type, run
`contracts:generate` and commit the regenerated files with the change.

`contracts/fixtures/` holds Practice command envelopes; `src-tauri/src/tests.rs` checks that every invalid
one is rejected without changing the session.

### Command permissions

Every native command must appear in three places, and `scripts/ipc-capabilities.test.mjs` checks that they
agree with each other and with what the frontend calls:

- the handler list in `src-tauri/src/app_setup.rs` (`tauri::generate_handler!`);
- the command list in `src-tauri/build.rs` (`AppManifest::commands`);
- the allow list in `src-tauri/permissions/main-window.toml`, granted to the `main` window by
  `src-tauri/capabilities/main-window.json`.

The content security policy in `src-tauri/tauri.conf.json` limits the webview to its own bundle and the IPC
origin.

## Shortcuts and the shell

The shell worker (`src-tauri/src/shell/worker.rs`) is one thread that receives commands from the tray,
hotkeys, URL triggers and the runtime, runs timed checks (pill deadline, recorder timeout, lost key-ups,
Accessibility revocation) and dispatches the resulting actions. Shortcuts the Carbon hotkey API can express
are registered through `tauri-plugin-global-shortcut`; the rest (modifier-only shortcuts, two-key chords,
Fn) go through a native `CGEventTap` in `native/shell.m`, decided by `keytap.rs` and `chord.rs`. Changing a
shortcut registers the new one before releasing the old one and rolls back on failure
(`shell/bindings.rs`). Defaults are in `crates/jargon-vault/src/preferences.rs`: dictation
`Control+Shift+Space`, Prompt `Control+Shift+P`, Command `Control+Shift+C`, cancel `Escape`.

Auto Prompt is a macOS Services entry declared in `src-tauri/Info.plist` (`Auto Prompt with Jargon` and
`Auto Prompt with Jargon (Copy)`) and handled by `native/services.m` and `runtime/auto_prompt.rs`.

## Rewrite routes

`Runtime` keeps one active route id (`rewrite_route_id` in `runtime/remote.rs`): 0 a local server
(llama.cpp, Ollama or LM Studio), 1 a bundled model, 2 an OpenAI key, 3 OpenRouter, 4 an Anthropic key,
5 Sign in with ChatGPT, and 6 and above a command-line tool (`local_cli::Provider::route_id`). Selecting a
route deactivates the others. Remote routes share one preview and send lifecycle in `runtime/remote.rs`;
local routes go through `runtime/composition.rs`. Every route builds its request with `jargon-compose` and
validates the returned JSON with the same validator before anything is shown or delivered.

Image input for Command is decided in `runtime/command_vision.rs`: a screenshot is attached only when the
model's capability is known to include images, Screen Recording is allowed, and the user has turned on
screen access for Command and screenshot sharing for that provider. Unknown capability counts as no image
input. See [providers.md](providers.md) for what each route needs and sends, and
[privacy.md](privacy.md) for storage and retention.

## Tests

- Rust: unit tests sit next to the code (`tests.rs` files and `#[cfg(test)]` modules) and in some crates'
  `tests/` directories. `cargo test --locked --workspace` runs them. Tests that need real model files or the
  real Keychain are `#[ignore]`d.
- JavaScript: `scripts/*.test.mjs`, run with `bun run test` (`node --test`). They cover frontend logic and
  repository invariants such as the IPC permission check above.
- Python: `bun run test:py` runs the evaluation tools' tests (`eval/`, `eval/vision/`) and the release
  script tests in `scripts/`.
- `bun run check` runs formatting, lint, types, all of the above, Clippy, the contract checks and the
  production build.

## iOS

`apps/ios` is a separate Swift app with its own package, `JargonKit`. It does not link any Rust. It shares
concepts rather than code: the modes (Plain, Prompt, Command, Auto Prompt), phrase mappings and the
built-in roles. `Tests/JargonCoreTests/BuiltInRolesParityTests.swift` reads the desktop sources
(`crates/jargon-compose/src/roles.rs`, `policy-v5.txt`, `src/roles.ts`) and fails when the roles drift;
`PhraseMappingParityTests.swift` ports the desktop mapping resolver tests case by case. See
[apps/ios/README.md](../apps/ios/README.md).

## Where to start reading

1. `src-tauri/src/main.rs` and `app_setup.rs`: what starts, in what order, and every IPC handler.
2. `src-tauri/src/dictation.rs`: the session phases and the snapshot the interface renders.
3. `src-tauri/src/runtime.rs`: recording, recognition and delivery from key-down to paste.
4. `src-tauri/src/shell/worker.rs` and `shell/reducer.rs`: how a key press becomes a runtime action.
5. `crates/jargon-compose/src/lib.rs`: what a rewrite request contains and how results are validated.
6. `src-tauri/src/runtime/remote.rs` and `runtime/contextual.rs`: remote routes and the Command shortcut.
7. `src/App.tsx`, `src/useAppState.ts` and `src/ipc.ts`: how the interface subscribes and sends intents.
