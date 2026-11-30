# jargon-bundled-rewrite

Offline rewriting on macOS arm64 with a downloaded or imported GGUF model, served by a sandboxed llama.cpp worker. No model is selected or started automatically.

`BundledRewriteService` is the entry point: `catalog`, `snapshot`, `install_download`, `import_files`, `select`, `load`, `prepare`, `dispatch`, `cancel_current`, `unload` and `remove`. The host executable must call `run_worker()` when `is_worker_invocation()` is true, before starting Tauri. Requests go to the worker over HTTP on a Unix socket and reuse the compiler, tokenizer and result validator of `jargon-local-endpoint`.

## Models

The installer accepts only the profiles pinned in `catalog.rs` (Qwen3 4B, Qwen2.5 1.5B and 7B, Granite 4.0 Micro, Phi-4 Mini, Mistral 7B) and the pinned llama.cpp b11046 archive. Every profile is experimental: a result that passes validation is not proof of quality.

## Limits

- Load: 60 seconds, including rehashing and readiness.
- Generation: the 30-second absolute deadline of `jargon-local-endpoint`.
- Memory: the parent, supervisor and llama.cpp server are sampled every 20 ms. macOS memory pressure at warning level, a resident or physical total over 10 GiB, or unavailable telemetry stops the worker.
- One heavy path at a time: `SharedInferenceGate` fails fast, so unload rewriting before recording and unload or park speech before loading a rewrite model.

Cancelling revokes the request and kills the worker's process group. A response must pass validation against the current identity and policy before `unload`, because unloading revokes it.

## Integrity

Downloads are checked for size, SHA-256, GGUF magic and an exact runtime file inventory in private staging, then activated with a rename. Runtime symlinks are resolved against the inventory and stored as regular files. Every load rehashes the model and each runtime file; a detected failure stays reported until the model is removed or reinstalled.

A download keeps what has arrived in `staging/<sha256>.part` and resumes with a `Range` request after a cancel, a dropped connection or a restart; a server that ignores the range restarts the file. A file that fails its hash is deleted. At startup, a `.part` file more than seven days old, or whose model is already installed, is removed. Redirects are followed only to the https hosts allowlisted in `install.rs`.

## Testing

`cargo test --locked -p jargon-bundled-rewrite` from `apps/desktop`. The process and sandbox tests need normal macOS process permissions; inside another sandbox `sandbox-exec` can fail regardless of the code.

Three examples run against real files, which must stay outside Git: `offline_fixture ROOT WORKER MODEL_ID RUNTIME_ARCHIVE MODEL_FILE [download]` installs and evaluates synthetic requests; `lifecycle_fixture ROOT WORKER MODEL_ID` checks cancellation, window overflow and the 60-second hung-worker deadline; `window_fixture ROOT WORKER MODEL_ID` checks that text within the byte limit but over the token window is rejected before generation.
