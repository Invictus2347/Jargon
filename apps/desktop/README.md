# Jargon desktop

The macOS app: a Tauri 2 shell with the native side in Rust (`src-tauri/` and `crates/`) and the
interface in React and TypeScript (`src/`). Rust owns sessions, permissions, consent, capture,
provider requests and insertion; the interface renders the snapshots Rust sends it. See
[architecture](../../docs/architecture.md) for the module map.

## Requirements

- An Apple Silicon Mac. The app targets `aarch64-apple-darwin` and macOS 15 or later.
- Xcode with its command-line tools.
- CMake (needed to build whisper.cpp through `whisper-rs-sys`).
- Rust 1.94.0 with rustfmt, Clippy and the `aarch64-apple-darwin` target. `rust-toolchain.toml`
  pins it, so `rustup` installs it on first use.
- Bun 1.3.13 (`packageManager` in `package.json`) and Node 22. CI uses Node 22.23.1.
- Python 3, which runs the evaluation and release-script tests, and `uv`, which runs Ruff
  (`uvx ruff`).

Model weights and provider credentials are not needed to build. Native build caches under
`target/` can take tens of gigabytes.

## Build and run

From `apps/desktop`:

```sh
bun install --frozen-lockfile
cargo fetch --locked
bun run check
bunx tauri dev
```

`bunx tauri dev` starts the Vite server on `127.0.0.1:1420` and the native app. To build an app
bundle:

```sh
bun run bundle
open target/release/bundle/macos/Jargon.app
```

`bun run bundle` first builds the `jargon-update-helper` binary and packages it inside the app.
`bun run bundle --debug` builds a debug app. The bundle identifier is `com.jargon.desktop`.

### Keeping macOS permissions across rebuilds

macOS ties the Microphone, Accessibility and Keychain grants to the app's code signature. An ad-hoc
signature changes on every build, so those grants are lost each time. `bun run bundle` therefore
signs with the first valid "Apple Development" certificate in your keychain (a free Apple ID in
Xcode can create one) and prints a warning when it falls back to ad hoc. To choose a certificate:

```sh
security find-identity -v -p codesigning
JARGON_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)" bun run bundle
codesign -dv target/release/bundle/macos/Jargon.app   # Authority= shows the identity
```

Keep the identity in your shell, not in the repository. Signed and notarised release builds are
described in [docs/RELEASE.md](docs/RELEASE.md).

## Checks

`bun run check` covers, in order: formatting (Prettier, rustfmt, Ruff),
ESLint and Ruff lint, TypeScript, asset checks, the JavaScript tests in `scripts/*.test.mjs`, the
Python tests (evaluation, source archive, release manifest), `cargo test --locked --workspace`,
Clippy with warnings denied, the generated-contract check and drift test, and the production
frontend build. CI runs the same steps, then builds the app bundle and verifies its identifier and
signature.

`bunx tauri dev` builds are not signed with your identity, so macOS may ask for Microphone and
Accessibility again after a rebuild; use `bun run bundle` when you need the grants to last.

`src-tauri/`, every crate in `crates/` and `eval/runner` form one Cargo workspace with one
`Cargo.lock`. Types shared with the interface are generated from Rust into `contracts/` and
`src/generated/contracts.ts`; after changing one, run `bun run contracts:generate` and commit the
result.

### Local pipeline qualification

An ignored test runs a synthetic WAV through the production speech and bundled rewrite gates. It
needs downloaded model files and fails if the rewrite does not pass validation:

```sh
JARGON_QUALIFY_SPEECH_ROOT=/path/to/speech-models \
JARGON_QUALIFY_BUNDLED_ROOT=/path/to/rewrite-models \
JARGON_QUALIFY_WAV=/path/to/mono16.wav \
cargo test --locked -p jargon-desktop qualify_local_pipeline -- --ignored --nocapture
```

- `JARGON_QUALIFY_SPEECH_ROOT`: directory holding the Parakeet speech model.
- `JARGON_QUALIFY_BUNDLED_ROOT`: directory holding the bundled rewrite models.
- `JARGON_QUALIFY_WAV`: mono 16-bit PCM WAV to transcribe.
- `JARGON_QUALIFY_MODEL` (optional): bundled rewrite model id; defaults to the large model.

It proves the gates and adapters only, not the microphone or the interface.

## Other tools

- [Browser preview](docs/PREVIEW.md): every screen of the interface in a browser with a fake native
  layer (`bun run preview:ui`). It cannot record, transcribe or insert.
- [Evaluation](eval/README.md): synthetic rewrite and screenshot corpora with local runners and
  human-rating tools.

## Notices

`licenses/` holds third-party notices and the dependency inventory, which ship inside the app.
`provenance.json` records the code adapted from [Handy](https://github.com/cjpais/Handy). Speech and
rewrite model weights are downloaded by the user and keep their own licences; their sources are
pinned in `crates/jargon-speech/src/catalog.rs` and `crates/jargon-bundled-rewrite/src/catalog.rs`.

See also the root [README](../../README.md), [privacy](../../docs/privacy.md),
[providers](../../docs/providers.md), [contributing](../../CONTRIBUTING.md) and
[security](../../SECURITY.md).
