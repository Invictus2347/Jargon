# jargon-sync

Cancellation and lock handling shared by the native service crates (`jargon-direct-api`,
`jargon-openrouter`, `jargon-local-endpoint`).

- **`CancellationToken`.** Clones share one cancellation. Blocking code checks `is_cancelled`; async code
  awaits `cancelled()`, which wakes as soon as the token is cancelled or its shared lease runs out, so no
  caller polls on a timer.
- **`lock`.** The lock-poisoning policy: a poisoned mutex returns the caller's own "state unavailable" error
  and never the guard, so state left half-changed by a panic is not used again.

From `apps/desktop`:

```sh
cargo test --locked -p jargon-sync
```
