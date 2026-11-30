# jargon-latency

Content-free timing spans for the dictation pipeline in debug and development builds. A record is a closed span name, a duration and an offset from the session's key-down, so it cannot carry text or identifiers. Release builds compile every entry point to a no-op.

Entry points: `begin_session`, `mark_release`, `timer(span)`, `record`, `record_duration`, `snapshot` and `reset`.

## Testing

`cargo test --locked -p jargon-latency` from `apps/desktop`.
