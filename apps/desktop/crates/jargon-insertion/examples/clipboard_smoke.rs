#[cfg(all(target_os = "macos", feature = "native-fixture"))]
fn main() {
    // Reader half of the cross-process promise check: `clipboard_smoke read <pasteboard>`.
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|arg| arg == "read") {
        let name = std::ffi::CString::new(args.get(2).cloned().unwrap_or_default()).expect("name");
        std::process::exit(i32::from(!jargon_insertion::native_fixture_read(&name)));
    }
    let results = jargon_insertion::native_fixture_clipboard_checks();
    for (name, pass) in [
        "empty_clipboard_restore",
        "rich_formats_restore",
        "concurrent_copy_wins",
        "unsupported_format_refused",
        "same_text_new_ownership_preserved",
    ]
    .into_iter()
    .zip(results)
    {
        println!("{name}={pass}");
    }
    let own = std::env::current_exe().expect("own path");
    let own = std::ffi::CString::new(own.to_str().expect("utf-8 path")).expect("path");
    let promise = jargon_insertion::native_fixture_promise_checks(&own);
    for (name, pass) in [
        "text_view_paste_is_a_receipt_then_prior_clipboard_returns",
        "read_before_the_chord_is_not_a_receipt",
        "unread_paste_keeps_the_transcript",
        "newer_copy_survives_restore",
        "newer_copy_survives_keep",
        "other_process_read_is_a_receipt",
    ]
    .into_iter()
    .zip(promise)
    {
        println!("{name}={pass}");
    }
    if !results.into_iter().chain(promise).all(|pass| pass) {
        std::process::exit(1);
    }
}
#[cfg(not(all(target_os = "macos", feature = "native-fixture")))]
fn main() {
    eprintln!(
        "This synthetic named-pasteboard check requires macOS and --features native-fixture."
    );
    std::process::exit(1);
}
