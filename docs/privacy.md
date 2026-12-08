# Privacy and data flow

This page describes what the macOS app does with your data, as implemented in
`apps/desktop`. Jargon has no server, account system, analytics or telemetry of
its own. Every network request it makes is listed under
[Network hosts](#network-hosts).

## What stays on your Mac

- **Audio.** The microphone is opened only while you record. Samples are held in
  memory (at most 120 seconds per recording) and passed over a private pipe to a
  local speech worker process. Audio is never written to disk and never sent
  anywhere.
- **Speech recognition.** Parakeet and Whisper models run locally. After a model
  is downloaded, dictation works offline.
- **Plain dictation.** With no rewrite provider, or with a model on this Mac
  (a downloaded llama.cpp model, or an Ollama or LM Studio server on loopback),
  the text never leaves the Mac.
- **Local OCR.** Reading a window with local OCR recognises its pixels on the
  Mac. The image is not sent anywhere; sending the recognised text is a separate
  choice covered by the text consent below.
- **Term matching.** The optional term-matching model compares your request
  with Jargon's bundled vocabulary on the Mac, so a Prompt rewrite can name the
  right term of art even when you describe the idea in other words. Your
  request text is never sent anywhere for this; the model is a lookup table
  that runs in the app's own process. It is off until you download a model and
  choose it.
- **Settings, mappings, code phrases and corrections** are kept in an encrypted
  local vault (see [Storage](#storage-on-disk)).

## What is sent, to whom, and when

Nothing is sent unless you have connected a provider and chosen it as the
rewriter. What can be sent depends on the route and on the consent you gave it.

| Route                                                    | Who receives it                                    | What can be sent                                                                           |
| -------------------------------------------------------- | -------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| On-device model, Ollama, LM Studio                       | Nobody: runs on this Mac (loopback only)           | —                                                                                          |
| OpenAI API key                                           | `api.openai.com`                                   | Text; a focused-window screenshot if you allow it and the model reads images               |
| Anthropic API key                                        | `api.anthropic.com`                                | Text; a focused-window screenshot if you allow it and the model reads images               |
| OpenRouter                                               | `openrouter.ai`, routed only to OpenAI (see below) | Text; a focused-window screenshot if you allow it and the model reads images               |
| Sign in with ChatGPT                                     | `api.openai.com`, using your ChatGPT sign-in       | Text; a focused-window screenshot if you approve screen sharing and the model reads images |
| A command-line tool you installed (Claude Code, Gemini…) | The tool, which talks to its own vendor            | Text only. Command-line routes never receive images.                                       |

"Text" is made of separate data classes, and each API-key provider has its own
consent for them. The Providers page lists them as:

- **Your text**: the dictated words (or, for Auto Prompt, the selected text).
- **Your writing style settings**.
- **Your phrases**: personal mappings and code phrases.
- **Selected text and screen text**: text read from the focused app for
  Command or a reply.
- **Screenshots of your focused window**.
- **Names of your connected apps**.

Your text and your writing style settings are always part of a rewrite request;
the others are off until you tick them for that provider. A consent is tied to
that provider, model and endpoint; changing any of them asks again.

For Sign in with ChatGPT and the command-line tools, screen text is approved in
Settings for one rewriter at a time. Another rewriter never inherits that
approval. For a ChatGPT sign-in whose model reads images, the same approval
covers the window screenshot.

### Send step and auto-send

A remote rewrite started from a hotkey stops at a Send step in Jargon, which
shows the exact request body that will be sent (for an image, a description of
the image instead of its bytes). Each remote route, including each installed
command-line tool, has its own "always send" opt-in that skips that step for
hotkey rewrites. Every opt-in is off until you turn it on. Local routes have no
Send step because nothing leaves the Mac.

Requests to the OpenAI API and ChatGPT set `store: false`. OpenRouter requests
pin the provider to OpenAI with fallbacks disabled and `data_collection: deny`.
Each provider still applies its own retention, logging and billing terms.

### Command and screenshots

Command (the contextual hotkey) reads the selected text, or the visible text of
the focused window when nothing is selected, and applies your spoken
instruction to it. It reads nothing unless you have turned on Command's screen
access in Settings. Selected and window text are read through Accessibility,
never through the clipboard; password fields, password managers and the lock
screen are skipped.

If the chosen model reads images, Command can also attach a screenshot of the
focused window. This happens only when all of these are true:

1. Command's screen access is on.
2. Screen Recording is allowed for Jargon in System Settings.
3. "Screenshots of your focused window" is on for that provider (for a ChatGPT
   sign-in, its screen sharing approval).
4. The provider's own model information says the model accepts images. A model
   whose image support is unknown is treated as text-only.

Once those are set, the Command hotkey sends the screenshot without asking per
image. Every such request is marked:

- the recording pill shows **+ screenshot** while the request is in flight;
- the delivery note says **with screenshot** (for example "Inserted · with
  screenshot" or "Copied · with screenshot");
- a History entry saved from that request is labelled **Sent a screenshot**.
  History stores that label, not the image.

The separate Screenshot source (menu bar: "Use focused window screenshot")
shows the image first and asks you to approve each one. A captured screenshot
is kept in memory only, is used within 30 seconds of capture and is discarded
after 60 seconds.

### Auto Prompt

Auto Prompt (right-click selected text > Services > Auto Prompt with Jargon)
receives only the text macOS passes for that one request. Empty selections and
selections over 8,000 characters are refused and nothing is changed. The text
is treated like dictated text for Prompt: your mappings, role and selected text
model apply, under that provider's existing consent and auto-send setting. The
result replaces the selection through the Services reply. When it cannot (the
provider is waiting for Send, the reply takes too long, or you used the
"Auto Prompt with Jargon (Copy)" entry on read-only text), the prompt is kept in
Jargon for you to copy; it is not pasted later or put on the clipboard on its
own. History, when on, labels the entry as a selection.

### Command-line tools

Jargon runs the tool you installed, as you, under its own sign-in. It does not
read, copy or forward the tool's credential files. The prompt is passed on
stdin, as an argument, or in a private file deleted after the call, depending
on the tool. Claude Code runs with `--no-session-persistence` and Codex with
`--ephemeral`, so neither saves the session; the Providers page marks them
"keeps no transcript". Claude Code also loads none of your settings files
(`--setting-sources ""`), so your hooks and plugins do not see the request.
Every other tool is marked "may keep a transcript of each request on disk": it
runs with its own settings, and Jargon has no control over what it records.
Per-tool flags are listed in [providers.md](providers.md#a-command-line-tool-you-installed).

### Isolated Codex profile

The optional skill destination creates a separate Codex profile under
Jargon's app data folder (`codex-skill-profile-v1`). Jargon never copies an
existing Codex login; you sign in to that profile yourself, and Codex stores its
own credentials there as a file, outside Jargon's vault and Keychain items.
Skill copies you confirm are also plain files in that profile. Disconnecting
in Jargon does not sign out of or delete the profile.

## Pasting and the clipboard

To insert text, Jargon puts it on the clipboard as a promise, posts the paste
keystroke, and restores your previous clipboard once the target app has read
the text. The item is marked with the `org.nspasteboard` transient and
concealed types, so clipboard managers that honour them skip it. If you copied
something else in the meantime, Jargon leaves the clipboard alone. Jargon
pastes only; it does not press Return or submit anything.

If pasting is not safe (the app or focused field changed, or there is no text
field), the result is copied instead and the pill says why.

## Storage on disk

Everything lives under `~/Library/Application Support/com.jargon.desktop/`,
which Jargon creates with mode `0700`.

| Path                              | Contents                                                      | Protection                          |
| --------------------------------- | ------------------------------------------------------------- | ----------------------------------- |
| `vault/personal.db`               | Settings, mappings, code phrases, style rules, roles          | SQLCipher, key in Keychain          |
| `vault/history.sqlcipher`         | History (only when History is on)                             | SQLCipher, separate key in Keychain |
| `diagnostics/events.json`         | Content-free diagnostic events                                | Plain JSON, no content              |
| `speech/`                         | Downloaded speech models                                      | Checksummed on download             |
| `speech/rewriting/`               | Downloaded on-device rewrite models and the llama.cpp runtime | Checksummed on download             |
| `speech/meaning/`                 | Downloaded term-matching models, with their MIT license text  | Checksummed on download and on load |
| `local-cli/local-cli-models.json` | The model name you chose for each command-line tool           | Plain JSON                          |
| `codex-skill-profile-v1/`         | Optional isolated Codex profile                               | Managed by Codex                    |
| `updates/`                        | Update recovery state                                         |                                     |

The vault uses SQLCipher with a random 256-bit key per store. No plaintext
fallback is accepted.

### Keychain

| Keychain service                          | Holds                                        |
| ----------------------------------------- | -------------------------------------------- |
| `com.jargon.desktop.vault`                | The keys for the settings and History stores |
| `com.jargon.desktop.providers.openai`     | Your OpenAI API key                          |
| `com.jargon.desktop.providers.anthropic`  | Your Anthropic API key                       |
| `com.jargon.desktop.providers.openrouter` | Your OpenRouter key                          |
| `com.jargon.desktop.providers.chatgpt`    | Your ChatGPT sign-in tokens                  |

Disconnecting a provider deletes its Keychain item; if the deletion fails,
Jargon reports it and does not reuse the key. Removing an OpenRouter key
locally does not revoke it on OpenRouter.

Deleting the app does not remove Keychain items or the app data folder. To
uninstall completely, also delete
`~/Library/Application Support/com.jargon.desktop/` and, in Keychain Access,
the items whose service starts with `com.jargon.desktop.`.

## History

History is off by default. When it is on, nothing is saved automatically: a
draft or its Original is stored only when you press **Save to history** or
**Save original**. Saved text (never audio or images) is kept for 1, 7 or 30
days; the default is 7, and shortening the period removes older entries. The
store holds at most 1,000 entries and 16 MB. Entries can be deleted
individually or all at once, and turning History off deletes everything saved.
Export writes the selected entries to a file you choose; exported files are
outside Jargon's retention and deletion.

## Lock, sleep, close and quit

When the Mac sleeps or the screen locks, when the session becomes inactive,
when you close the Jargon window, and when you quit, Jargon:

- cancels recording and any provider request in flight;
- clears transcripts, rewrite results, captured text, screenshots and OCR text
  from memory;
- unloads the speech and on-device rewrite models;
- closes the History store;
- clears the diagnostics log.

A display change does the same, but keeps the microphone device and reloads the
speech model. A request a provider has already received cannot be recalled.

## Diagnostics

Diagnostics is on by default. It records only closed values: a request id, a timestamp, the stage
(capture, speech, rewrite, insertion and so on), the outcome (succeeded,
cancelled, permission denied, timed out…), a duration and version numbers.
There is no free-text field, so no transcript, prompt, image, credential,
window title or provider response can be recorded. Events older than seven
days are dropped, the log holds at most 4,096 events, and it is cleared on
lock, sleep, close and quit. Recording can be turned off. Export shows a
preview first and writes only to a file you pick.

## Network hosts

The app itself contacts only these hosts, each for the feature listed.

| Host                                                 | When                                                                |
| ---------------------------------------------------- | ------------------------------------------------------------------- |
| `huggingface.co`, `cdn-lfs.huggingface.co`, `cdn-lfs.hf.co`, `cdn-lfs-us-1.hf.co`, `us.aws.cdn.hf.co`, `cas-bridge.xethub.hf.co` | Downloading an on-device rewrite model; downloading a term-matching model when you click Download under Term matching |
| `github.com`, `release-assets.githubusercontent.com` | Downloading a speech model from this repository's `models-v1` release; downloading the pinned llama.cpp runtime for on-device rewriting |
| `api.openai.com`                                     | OpenAI API key route; ChatGPT model list and requests               |
| `auth.openai.com`                                    | Signing in with ChatGPT and refreshing that sign-in                 |
| `api.anthropic.com`                                  | Anthropic API key route and its model list                          |
| `openrouter.ai`                                      | Connecting OpenRouter, its model information, and requests          |
| `127.0.0.1` / `localhost`                            | Ollama, LM Studio, and the ChatGPT and OpenRouter sign-in callbacks |

Speech-model downloads start at this repository's release downloads on
`github.com` and follow redirects only to the hosts named in `allowed` in
`apps/desktop/crates/jargon-speech/src/install.rs`. The request carries no
account, identifier or dictation content; GitHub sees the IP address and which
file was asked for, as with any download.

Rewrite-model downloads follow redirects only to the Hugging Face and GitHub
download hosts named in `allowed` in
`apps/desktop/crates/jargon-bundled-rewrite/src/install.rs`.

Term-matching downloads happen only when you click Download under Models >
Term matching. They fetch two files (`model.safetensors` and `tokenizer.json`)
of Minish Lab's `potion-base-8M` or `potion-base-32M` from `huggingface.co` at
a pinned revision, check each file's size and SHA-256, and follow redirects
only to the same allowed hosts. The request carries no account, identifier or
dictation content. Once a model is chosen, matching runs on the Mac; it adds no
network request and sends nothing to any rewrite provider beyond the terms the
rewrite already names.

Command-line tools and the isolated Codex profile make their own network
requests to their vendors; Jargon does not see or proxy them. The webview's
content security policy allows no network connections other than to the app
itself.
