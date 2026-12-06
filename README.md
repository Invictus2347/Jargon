# Jargon

Jargon is a dictation app for macOS, with a companion iPhone app. Hold a shortcut, speak, and the
text is pasted into the app you are using. Speech is recognised on your Mac by a model you download
once; plain dictation needs no account, no provider and no network after that. If you want more than
a transcript, Jargon can have a text model rewrite what you said: one running on your Mac, your own
API key, your ChatGPT sign-in, or a command-line AI tool you already installed. Nothing is sent
anywhere unless you connect a provider and choose it.

**[Download for Mac](https://github.com/Invictus2347/Jargon/releases/latest/download/Jargon.dmg)** ·
[Website](https://jargon-waitlist.vercel.app) ·
[All releases](https://github.com/Invictus2347/Jargon/releases)

## Install

Jargon needs an Apple Silicon Mac with macOS 15 or later.

**Download.** Get [Jargon.dmg](https://github.com/Invictus2347/Jargon/releases/latest/download/Jargon.dmg),
open it and drag Jargon to Applications. Releases are not notarised by Apple yet, so the first time
you open Jargon macOS says it could not verify the app: open **System Settings › Privacy &
Security**, scroll to the message about Jargon and choose **Open Anyway**. You do this once.

**Or from Terminal**, which skips that prompt because macOS does not quarantine files fetched with
`curl`:

```sh
curl -fsSL https://raw.githubusercontent.com/Invictus2347/Jargon/main/install.sh | sh
```

[install.sh](install.sh) downloads the same disk image, checks it against the SHA-256 published
with the release, copies Jargon to `/Applications` and opens it. It never asks for `sudo`.

**First run.** Jargon walks you through three steps, about a minute plus the model download:

1. Allow the **Microphone**.
2. Pick a speech model. Parakeet V3 is the recommended one, about 480 MB, downloaded once.
3. Allow **Accessibility**, so Jargon can paste into the app you are using.

Then hold **Control+Shift+Space**, speak, and let go. Rewriting (Prompt and Command) is optional and
is set up under **Providers** when you want it.

**Updating.** There is no updater: download the new version, or run the Terminal command again.
Until releases are signed with a Developer ID, macOS treats each version as a different app, so
after an update remove the old Jargon row under Privacy & Security › Accessibility and allow the
new one, and choose **Always Allow** if macOS asks about Jargon's Keychain items.

**Uninstalling.** Quit Jargon and delete it from Applications. Settings and downloaded models are
in `~/Library/Application Support/com.jargon.desktop`; its keys are the Keychain items whose name
starts with `com.jargon.desktop`.

To build it yourself instead, see [Build from source](#build-from-source).

## What it does

Three global shortcuts, one per mode, plus a Services menu item:

| Mode        | Default shortcut    | What happens                                                                                                                                         |
| ----------- | ------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| Dictation   | Control+Shift+Space | Pastes what you said, after your personal phrase swaps.                                                                                              |
| Prompt      | Control+Shift+P     | A text model rewrites your rough request into a clean prompt, in the role you picked (software engineer, lawyer, and so on).                         |
| Command     | Control+Shift+C     | A spoken instruction ("reply to this", "make this shorter") applied to the selected text, the focused window's text, or a screenshot of that window. |
| Auto Prompt | Services menu       | Select text in any app, right-click, Services > Auto Prompt with Jargon: the selection is rewritten into a prompt in place.                          |

- Shortcuts can be almost any key combination, including modifier-only chords, fn and two-key
  pairs, as hold-to-talk or press-to-toggle. Escape cancels.
- Personal phrases and code phrases are swapped in on the Mac before any model sees the text. A
  code phrase pastes its saved text exactly and is never rewritten.
- The original transcript is kept unchanged beside every rewrite.
- If pasting is not safe (a password field, the app changed while you spoke, no text field), the
  text is copied instead and the recording pill says why. Your previous clipboard is restored after
  a paste. Jargon never presses Return or submits anything.

Speech models (downloaded on first run, checked against pinned SHA-256 hashes): Parakeet V3
(recommended) and Whisper Small, Medium, Large Turbo and Large.

Rewrite routes, chosen under **Providers › Rewrite with**:

- **On this Mac**: a downloaded GGUF model run by a pinned llama.cpp build (Qwen3 4B, Qwen2.5,
  Granite 4.0 Micro, Phi-4 Mini, Mistral 7B), or a model served by Ollama or LM Studio on loopback.
- **Your API key**: OpenAI, Anthropic or OpenRouter. Keys are stored in the macOS Keychain and the
  provider bills you directly.
- **Sign in with ChatGPT** (experimental): OpenAI's browser sign-in for third-party apps. OpenAI
  allows plan usage only for apps it has approved, and Jargon's approval is not confirmed, so
  sign-in can succeed while rewrite requests are refused.
- **Your own CLI**: Claude Code, Codex, Gemini CLI, Grok, Cursor CLI, OpenCode, GitHub Copilot CLI, Qwen
  Code, Kimi Code or Antigravity, run under your own sign-in (see
  [Command-line tools](#command-line-tools)).

Prompt and Command use the one model you choose; Jargon never falls back to another. Details for
each route are in [docs/providers.md](docs/providers.md) and the full behaviour in
[docs/spec.md](docs/spec.md).

## Privacy

- Audio is held in memory, recognised on your Mac and never written to disk or sent anywhere. Plain
  dictation and every rewrite by a model on this Mac stay on the Mac.
- Only rewrites send anything, and only to the one provider you chose: the text, your writing-style
  settings and whatever else you allowed for that provider (phrases, screen text, a screenshot).
  **Test connection** sends one fixed request.
- A remote rewrite started from a shortcut waits until you press **Send**, which shows the exact
  request, unless you turned on "always send" for that provider.
- Command reads nothing from the screen until you turn that on. Once screen access, Screen Recording
  and a provider's screenshot sharing are all on, the Command shortcut can attach a screenshot of
  the focused window without asking each time; the pill, the delivery note and History mark every
  request that carried one.
- Settings, phrases and History (off by default) are stored encrypted, with the keys in your
  Keychain. Diagnostics, on by default, record only closed values (stage, outcome, timing), never
  text; they are never uploaded and can be turned off.
- The app has no server, account, analytics or telemetry.

Every host, storage location, Keychain item and consent rule is in
[docs/privacy.md](docs/privacy.md).

### Command-line tools

With a CLI route, Jargon starts the vendor's tool you installed, as you, under the tool's own
sign-in; it never reads, copies or forwards that tool's credentials. Each request runs
non-interactively in a scratch folder and is stopped after 90 seconds. How far Jargon can switch
off a tool's own tools and transcripts differs per tool; the
[table in docs/providers.md](docs/providers.md#a-command-line-tool-you-installed) lists the flags
for each. Using a subscription through a third-party app may fall outside the vendor's terms; check
them before choosing a CLI route.

## Requirements

macOS app:

- An Apple Silicon Mac with macOS 15 or later.
- To build: Xcode with its command-line tools, CMake, Rust 1.94.0 (pinned by
  `apps/desktop/rust-toolchain.toml`, with rustfmt, Clippy and the `aarch64-apple-darwin` target),
  Bun 1.3.13, Node 22, Python 3 and [uv](https://github.com/astral-sh/uv).

iPhone app:

- iOS 26 or later. To build: Xcode 26 and [XcodeGen](https://github.com/yonaskolb/XcodeGen). The
  JargonKit tests run on the Mac and need macOS 26.

## Build from source

### macOS

```sh
cd apps/desktop
bun install --frozen-lockfile
bun run check          # format, lint, types, all tests, Clippy, contract checks, frontend build
bunx tauri dev         # run the app in development
bun run bundle         # build target/release/bundle/macos/Jargon.app
```

`bun run bundle` builds with `--offline`, so run `bun run check`, `bunx tauri dev` or
`cargo fetch --locked` once first. No model weights or credentials are needed to build. The first build compiles whisper.cpp and the
other native dependencies and takes a while; build caches can use tens of gigabytes.

macOS ties Microphone and Accessibility grants to the app's signature. `bun run bundle` signs with
the first "Apple Development" certificate in your keychain, or with
`JARGON_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)"`, so the grants survive rebuilds;
without a certificate it falls back to an ad-hoc signature and macOS asks again after every build.
`bunx tauri dev` builds are not signed with your identity either, so macOS may ask again after a
rebuild.
See [apps/desktop/README.md](apps/desktop/README.md) for details and
[apps/desktop/docs/RELEASE.md](apps/desktop/docs/RELEASE.md) for signed, notarised builds.

On first run Jargon asks for the Microphone, downloads a speech model, and asks for Accessibility.
Each permission is requested only for the feature that needs it:

- **Microphone**: recording.
- **Accessibility**: pasting, reading the selected text and window text for Command, and
  modifier-only, fn and two-key shortcuts.
- **Screen Recording**: only if you turn on a feature that reads window pixels (Command
  screenshots, the screenshot source or local OCR).

Jargon asks for nothing else; it does not use Input Monitoring or Automation.

### iPhone

```sh
cd apps/ios
xcodegen generate
swift test --package-path Packages/JargonKit
xcodebuild -scheme Jargon -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
```

To run on a device you need your own bundle id prefix and App Group; see
[apps/ios/README.md](apps/ios/README.md).

## Repository layout

```
apps/desktop/    macOS app: Tauri 2 shell, Rust in src-tauri/ and crates/, React in src/
apps/ios/        iPhone app and keyboard: Swift, with the JargonKit package
brand/forest/    logo and colour sources
docs/            specification, architecture, providers, privacy, design notes
.github/         CI and the release workflow
install.sh       the Terminal installer for the latest release
```

Start with [docs/architecture.md](docs/architecture.md) for how the desktop app is put together.

## Contributing and security

See [CONTRIBUTING.md](CONTRIBUTING.md) for how to build, test and send a change. Report security
issues privately as described in [SECURITY.md](SECURITY.md), not in public issues. Participation is
governed by the [Code of Conduct](CODE_OF_CONDUCT.md).

## Acknowledgements

- [Handy](https://github.com/cjpais/Handy) (MIT): the desktop app was bootstrapped from Handy, and
  its microphone capture and layout-aware paste key lookup are adapted from Handy's code. What was
  taken is listed in [apps/desktop/provenance.json](apps/desktop/provenance.json), with the notice in
  [apps/desktop/licenses/Handy-MIT.txt](apps/desktop/licenses/Handy-MIT.txt). Handy's model catalog
  was also the reference for which speech model files to pin.
- Speech recognition uses [transcribe-rs](https://crates.io/crates/transcribe-rs),
  [whisper.cpp](https://github.com/ggml-org/whisper.cpp) through whisper-rs, and ONNX Runtime, with
  NVIDIA's Parakeet TDT 0.6B V3 and OpenAI's Whisper models. Jargon downloads the model files from
  this repository's own [speech model release](https://github.com/Invictus2347/Jargon/releases/tag/models-v1), which lists
  each file's source, licence and SHA-256.
- On-device rewriting runs [llama.cpp](https://github.com/ggml-org/llama.cpp) with models
  downloaded from [Hugging Face](https://huggingface.co).
- Built with [Tauri](https://tauri.app) and [React](https://react.dev).

Third-party notices for every dependency are in
[apps/desktop/licenses/](apps/desktop/licenses/). Downloaded model weights keep their own licences.

## Licence

[MIT](LICENSE). Third-party code, assets and model weights keep their own terms.
