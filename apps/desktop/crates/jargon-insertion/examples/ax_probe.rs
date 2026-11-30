//! Device probe for the window reader: shows what the native walker sees in whatever window is
//! in front after a delay, and what the thread extractor makes of it. Use it to check a real
//! mail window (is the page's accessibility tree exposed at all, are Gmail's DOM classes
//! present, which message is chosen as the reply target) without running the app.
//!
//!   cargo run --example ax_probe -- [delay_seconds] [dump_path]
//!
//! The terminal that runs it needs Accessibility permission. It prints the transcript the model
//! would receive plus counts; the raw node dump is written to `dump_path` only when given, since
//! it contains the window's text. Delete that file when done. Nothing is sent anywhere.
#[cfg(target_os = "macos")]
fn main() {
    use jargon_insertion::thread_extract::{extract, AxDump};
    use std::ffi::{c_char, c_void, CStr};
    #[repr(C)]
    struct WindowInfo {
        text: *mut c_char,
        reason: i32,
        source_app: [u8; 128],
        document_label: [u8; 1025],
        start: u32,
        length: u32,
        truncated: bool,
        has_bounds: bool,
        bounds: [f64; 4],
        source_digest: [u8; 65],
    }
    extern "C" {
        fn jargon_context_window_capture(
            guard: extern "C" fn(*mut c_void) -> bool,
            admit: extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char) -> bool,
            context: *mut c_void,
            output: *mut WindowInfo,
        );
        fn jargon_window_release_string(text: *mut c_char);
    }
    extern "C" fn guard(_: *mut c_void) -> bool {
        true
    }
    // Same refusal as the app: password managers and the lock screen are never read.
    extern "C" fn admit(
        _: *mut c_void,
        bundle: *const c_char,
        _: *const c_char,
        _: *const c_char,
    ) -> bool {
        if bundle.is_null() {
            return false;
        }
        // SAFETY: non-null, NUL-terminated and owned by the native caller for this callback.
        let bundle = unsafe { CStr::from_ptr(bundle) }.to_string_lossy();
        !jargon_insertion::secure_sources::denied(&bundle)
    }
    let mut args = std::env::args().skip(1);
    let delay: u64 = args.next().and_then(|v| v.parse().ok()).unwrap_or(5);
    let dump_path = args.next();
    eprintln!("Focus the window to read; capturing in {delay}s...");
    std::thread::sleep(std::time::Duration::from_secs(delay));
    let started = std::time::Instant::now();
    let mut info = WindowInfo {
        text: std::ptr::null_mut(),
        reason: 0,
        source_app: [0; 128],
        document_label: [0; 1025],
        start: 0,
        length: 0,
        truncated: false,
        has_bounds: false,
        bounds: [0.0; 4],
        source_digest: [0; 65],
    };
    // SAFETY: neither callback reads `context`, so null is fine; `info` is a `repr(C)` match for
    // the native `WindowInfo` and outlives this synchronous call.
    unsafe { jargon_context_window_capture(guard, admit, std::ptr::null_mut(), &mut info) };
    let elapsed = started.elapsed();
    if info.text.is_null() {
        let why = match info.reason {
            1 => "Accessibility is not granted to this terminal",
            2 => "app refused (password manager, lock screen or unidentifiable)",
            3 => "secure field or secure input in the window",
            4 => "the source changed during the read",
            5 => "no readable text",
            6 => "no focused window or unsupported content",
            7 => "deadline",
            _ => "unavailable",
        };
        println!("no capture ({}): {why}; {elapsed:?}", info.reason);
        return;
    }
    // SAFETY: a non-null `text` is a NUL-terminated `strdup` copy owned by this side.
    let raw = unsafe { CStr::from_ptr(info.text) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: released exactly once, after its last read above.
    unsafe { jargon_window_release_string(info.text) };
    let app = String::from_utf8_lossy(&info.source_app)
        .trim_end_matches('\0')
        .to_owned();
    let Some(dump) = AxDump::parse(&raw) else {
        println!("the native walker returned a dump this build cannot parse");
        return;
    };
    let with = |f: &dyn Fn(&jargon_insertion::thread_extract::AxNode) -> bool| {
        dump.nodes.iter().filter(|n| f(n)).count()
    };
    println!("app: {app} ({})  walk: {elapsed:?}", dump.app);
    println!(
        "nodes: {}  clipped: {}  text nodes: {}  with DOM classes: {}  web areas: {}",
        dump.nodes.len(),
        dump.clipped,
        with(&|n| !n.text.trim().is_empty()),
        with(&|n| !n.classes.is_empty()),
        with(&|n| n.role == "AXWebArea"),
    );
    let gmail = ["adn", "gD", "go", "g3", "a3s", "gmail_quote"];
    for class in gmail {
        println!(
            "  class .{class}: {}",
            with(&|n| n.classes.iter().any(|c| c == class))
        );
    }
    println!("focused nodes: {}", with(&|n| n.focused));
    println!("--- transcript ---");
    match extract(&dump) {
        Some(r) => {
            println!("{}", r.text);
            match r.facts {
                Some(f) => println!(
                    "--- facts: target {}/{} from {:?} <{:?}> basis {:?} complete {} ---",
                    f.target.index,
                    f.total_messages,
                    f.target.sender_name,
                    f.target.sender_email,
                    f.basis,
                    f.complete
                ),
                None => println!("--- not recognized as a mail thread (flat text) ---"),
            }
        }
        None => println!("(nothing readable)"),
    }
    if let Some(path) = dump_path {
        match std::fs::write(&path, raw) {
            Ok(()) => println!("raw dump written to {path} (contains window text; delete it)"),
            Err(error) => eprintln!("could not write {path}: {error}"),
        }
    }
}
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macOS only");
}
