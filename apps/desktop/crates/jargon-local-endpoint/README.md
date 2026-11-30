# jargon-local-endpoint

Rewrite adapter for a model server the user already runs on this Mac. It speaks to loopback addresses only
(`127.0.0.1`, `::1`, and `localhost`, which is sent to `127.0.0.1`); remote and LAN hosts, credentials,
paths, query strings and fragments are rejected. The client ignores proxy settings and follows no
redirects. It never installs, starts or downloads a server or model; the host does that (see
`src-tauri/src/runtime/local_runtimes.rs`).

Both protocols use the request compiled by `jargon-compose` and pass the reply through the same validator.
No partial output is shown.

## llama.cpp protocol (default)

Connecting reads `/health`, `/props`, `/v1/models`, `/apply-template` and `/tokenize`. The adapter applies
the server's own chat template and tokenizer, so input is counted exactly; input plus output reserve must
fit the reported context, capped at 8192 tokens. The counted tokens are sent to `/completion` with
temperature 0 and, as `json_schema`, only the `proposed` branch of the result schema
(`jargon_compose::proposal_schema`): a small model cannot then stumble into another outcome by its first
key, and an edit that is not needed comes back as the original text. The validator still accepts every
outcome. A fingerprint of the server's reported model, context,
template and tokenizer probes is rechecked before and after each request; this detects observable changes,
not a silent weight swap.

## OpenAI-compatible protocol (Ollama, LM Studio)

`Protocol::OpenAi` lists models with `GET /v1/models` and rewrites with one streamed
`POST /v1/chat/completions` (temperature 0, `response_format` with the same proposal-only schema). A 400, 422 or 501 is
treated as "no structured output" and the request is sent once more without `response_format`. Either way
the reply must be one JSON object; a single Markdown fence is unwrapped and a leading `<think>` block is
dropped. The stream has an 8-second idle limit inside a 20-second deadline. Ollama requests set
`keep_alive: "30m"` and LM Studio requests `ttl: 1800` so the model stays loaded between dictations. No API
key is sent.

These servers do not report a tokenizer or context size, so the budget is estimated at one token per three
bytes against an assumed 4096-token context, with the reply capped at 1536 tokens. Text that does not fit is
refused before sending. If the server reports far fewer prompt tokens than were sent, the prompt was cut and
the reply is refused.

`inspect` identifies Ollama (`/api/version`) or LM Studio (`/api/v0/models`) and lists chat models with the
image support each server reports; unknown counts as no image support, and an image is refused for a model
that did not report it. `warm_up` loads a model without generating and `test_connection` sends one short
request.

## Lifecycle

`connect` replaces any previous connection and cancels its work. Connection checks have a 10-second deadline;
preparation and completion share a 30-second deadline. `prepare` returns a bypass (Dictate, Literal, exact
code phrase) or a single-use prepared request; `dispatch` consumes it. `disconnect` and cancellation drop
prepared requests and unvalidated replies. Cancelling cannot stop the server's own work, only Jargon's use of
the result.

## Tests

Tests bind ephemeral loopback sockets with a synthetic tokenizer. From `apps/desktop`:

```sh
cargo test --locked -p jargon-local-endpoint
```

The `real_loopback` example runs one synthetic request against a server you have already started:
`cargo run --locked -p jargon-local-endpoint --example real_loopback -- <origin> <model>`. The
`real_server` test needs a running local model server, so it is ignored by default:

```sh
cargo test -p jargon-local-endpoint --test real_server -- --ignored --nocapture
```
