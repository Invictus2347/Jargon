# jargon-direct-api

Rewrite adapter for the OpenAI Responses API (`https://api.openai.com`) using the user's own API key. It also
provides the request lifecycle that `jargon-openrouter` reuses.

This is the API-key route. It is separate from Sign in with ChatGPT, which lives in
`src-tauri/src/chatgpt.rs` and uses a different protocol; do not pass a ChatGPT token to this crate.

- **Model.** `gpt-6-luna` with reasoning effort `none`.
- **Request.** Built by `jargon-compose`: the built-in policy as the system input, the compiled data as the
  user input, and the result schema as a strict JSON schema output format. The body sets `store: false`,
  `stream: false`, `background: false` and `truncation: "disabled"`. No tools, no conversation state, no
  fallback model.
- **Images.** `prepare_image` attaches one native PNG screenshot (at most 4 MiB) for the image route; the
  preview shows metadata, not bytes.
- **Transport.** Fixed HTTPS origin and path, no proxy, no redirects, no automatic retry. Text request
  bodies are limited to 64 KiB (an image request to 6 MiB on the wire) and responses to 128 KiB; result
  text over 16 KiB is rejected.
- **Lifecycle.** `prepare` returns either a local bypass or a prepared request whose `preview()` is the exact
  body. `dispatch` consumes it once, for the preview the user approved. The response must pass
  `validate` against the current identity and policy before the host shows it. Cancelling, disconnecting,
  changing the key or revoking consent discards in-flight and unreviewed results.
- **Errors.** Typed codes plus whether the request may have been received and whether usage may have been
  charged. Provider bodies, keys and request text are not included.
- **Key storage.** macOS Keychain, service `com.jargon.desktop.providers.openai`. Disconnect revokes the
  connection first, then deletes only that item; if deletion fails the connection stays inactive and
  deletion can be retried. It does not revoke the key at OpenAI.

Tests use synthetic loopback HTTP and an in-memory credential store; none call OpenAI. A native Keychain
round-trip test is `#[ignore]`d. From `apps/desktop`:

```sh
cargo test --locked -p jargon-direct-api
```

## One service, three routes

`Service<P: Protocol>` owns credentials, consent, previews, dispatch, cancellation and snapshots. Each
route supplies only its wire format through `Protocol`: OpenAI direct and OpenRouter share the OpenAI
protocol (`OpenAi::Direct`, `OpenAi::OpenRouter`), and Anthropic has its own in `anthropic`.

## Anthropic

`Service<anthropic::Anthropic>` is the same service on the Anthropic Messages API (`https://api.anthropic.com`,
`anthropic-version: 2023-06-01`) with the user's own key.

- **Model.** `claude-haiku-5-5` until the user picks another from their account's model list
  (`GET /v1/models`, fetched only when asked and only with a key stored). An explicit pick is kept.
- **Request.** When the model list reports structured-output support the result schema is sent as a JSON
  schema output format; otherwise it is appended to the system text. One non-streaming request; no tools,
  no fallback model, no redirects, no automatic retry.
- **Images.** When the model list reports image input for the selected model, `prepare_image` adds one
  native PNG screenshot (at most 4 MiB, 2048 px per edge and 2 megapixels). The preview shows its metadata.
- **Key storage.** macOS Keychain, service `com.jargon.desktop.providers.anthropic`. Disconnect deletes only
  that item; it does not revoke the key at Anthropic.

Consent, preview approval and receipt uncertainty work as above. The desktop host runs the OpenAI direct and
Anthropic routes on one API-key host (`src-tauri/src/runtime/api_connections.rs`).
