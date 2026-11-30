# jargon-insertion

Native target capture and one-shot text insertion on macOS, plus the read-only window and selection context readers. The desktop app decides whether to commit; this crate proves the target is unchanged and performs the paste once. No proof, text, clipboard content or target digest is logged or serialized.

`InsertionBroker` is the entry point: `permission_status`, `request_permission`, `capture_target`, `selection_preview`, `prepare` and `dispatch_once`. `auto` decides between paste and copy-only, `destination` classifies the focused app, and `thread_extract` turns a mail or chat window dump into a bounded reply context. The Objective-C side lives in `native/` and is reached only through `native.rs` and `window_native.rs`.

## Testing

`cargo test --locked -p jargon-insertion` from `apps/desktop` covers paste-or-copy logic and extraction fixtures without touching Accessibility or the pasteboard. `cargo run -p jargon-insertion --features native-fixture --example clipboard_smoke` exercises the real pasteboard on synthetic named pasteboards. The `ax_probe` example prints what the window reader sees in the front window and needs Accessibility permission.
