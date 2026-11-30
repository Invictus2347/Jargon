# Security policy

## Supported versions

Security fixes are made on the `main` branch and shipped in the next release. Only the latest
release is supported.

## Reporting a vulnerability

Report vulnerabilities privately through GitHub: open the repository's **Security** tab and choose
**Report a vulnerability**. Do not open a public issue, pull request or discussion for a security
problem.

Include:

- the commit you tested and your macOS (or iOS) version;
- the affected feature or route, what you expected and what happened;
- the smallest reproduction you can give, using synthetic data.

Never attach credentials, API keys, a vault database, a Keychain export, recordings or personal
transcripts. If a diagnostics export helps, review its preview first: it is designed to hold only
closed values, never text.

The maintainer replies in the private report, normally within a week. Please wait for a fix, or 90
days, before disclosing.

## Scope

In scope are weaknesses in Jargon's own code, in particular:

- **Credential handling.** API keys and ChatGPT sign-in tokens in the Keychain, the ChatGPT and
  OpenRouter browser sign-in flows, and anything that would expose a key or token to the interface,
  logs, diagnostics or another process. Jargon must never read a command-line tool's credentials.
- **Consent bypass.** Any way to send text, screen content or a screenshot to a provider without the
  consent the user gave for that provider and that kind of data, to send without Send when
  auto-send is off, or to reach a different provider, model or host than the one selected.
- **Capture gates.** Reading selected text, window text or a screenshot without the user's settings
  and macOS permissions allowing it, reading a password field, capturing more than the focused
  window, or keeping captured content after a purge (sleep, lock, close, quit).
- **Insertion.** Pasting into an app other than the one that was in front at the shortcut, pasting
  into a secure field, or pressing Return or submitting on the user's behalf.
- **Native boundaries.** IPC commands reachable without being on the allow list, renderer input
  accepted as proof of a target or a file, prompt or argument injection into a command-line tool,
  the loopback-only rule for local model servers, and the opt-in
  `jargon://dictation/{toggle,start,stop}` URL trigger
  (`apps/desktop/src-tauri/src/external.rs`), which any web page can open.
- **Downloads and the update path.** Accepting a speech model, rewrite model or llama.cpp runtime
  whose hash does not match its pin, following a redirect to a host that is not allowed, the signed
  offline update transaction in `apps/desktop/src-tauri/src/update_recovery/`, and the release
  workflow in `.github/workflows/release-candidate.yml`.

Out of scope:

- the behaviour of third-party services and tools (OpenAI, Anthropic, OpenRouter, ChatGPT, Ollama,
  LM Studio, and the command-line tools Jargon starts), including what they log or retain;
- attacks that already require control of the user's account or administrator access on the Mac;
- model output quality, including a model ignoring its instructions, unless it causes one of the
  in-scope effects above.
