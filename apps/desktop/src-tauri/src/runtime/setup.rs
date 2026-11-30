//! First-run setup: the microphone, Accessibility and Screen Recording
//! permissions, the Settings panes that grant them, and the relaunch that picks
//! up an Accessibility grant.
use super::{command_vision, contextual, insertion, screenshot, Runtime};
use jargon_domain::dictation::{fault, DictationFault};
use jargon_speech::CancellationToken;
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
pub(super) fn request_microphone(cancel: &CancellationToken) -> Result<(), DictationFault> {
    let denied = || {
        fault(
            "microphone_permission",
            "Allow Jargon in System Settings → Privacy & Security → Microphone, then start again.",
        )
    };
    let status = jargon_domain::native::microphone_access() as i32;
    match status {
        3 => return Ok(()),
        1 | 2 => return Err(denied()),
        _ => {}
    }
    let (tx, rx) = std::sync::mpsc::channel();
    jargon_domain::native::request_microphone(move |granted| {
        let _ = tx.send(granted);
    });
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        if cancel.is_cancelled() {
            return Err(fault("cancelled", "Recording cancelled."));
        }
        if Instant::now() >= until {
            return Err(fault(
                "permission_timeout",
                "Microphone approval is still pending. Allow access, then start again.",
            ));
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(true) => return Ok(()),
            Ok(false) => return Err(denied()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err(denied()),
        }
    }
}
#[cfg(not(target_os = "macos"))]
pub(super) fn request_microphone(_cancel: &CancellationToken) -> Result<(), DictationFault> {
    Ok(())
}

#[derive(serde::Serialize)]
pub(crate) struct SetupPermissions {
    microphone: &'static str,
    accessibility: bool,
    /// The latest dictation was copied instead of typed for lack of Accessibility.
    paste_refused: bool,
    screen_recording: bool,
    context: ContextStatus,
}
/// What the screen-context settings need to show: where captured text would go,
/// whether that is approved, and whether the rewriter can take a screenshot.
#[derive(serde::Serialize, Default)]
pub(crate) struct ContextStatus {
    /// Model name of the selected rewriter; `None` when none is connected.
    pub(super) rewriter: Option<String>,
    /// The provider it runs on, as the Providers page names it ("OpenAI API", "ChatGPT sign-in").
    pub(super) provider: Option<String>,
    /// Whether that model reads images, from the provider's metadata; `unknown` counts as no.
    pub(super) vision: Option<command_vision::Vision>,
    /// Opaque key for approving this exact rewriter (`context_share_route`).
    pub(super) route_key: Option<String>,
    pub(super) text_sharing: Option<contextual::TextSharing>,
    /// The selected rewriter accepts images.
    pub(super) images: bool,
    /// The provider's standing image sharing is on.
    pub(super) image_sharing: bool,
}

#[tauri::command]
pub(crate) fn setup_permission_status(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Runtime>,
) -> SetupPermissions {
    observed_setup_permissions(&app, &runtime)
}

/// Maps AVAuthorizationStatus (0 not determined, 1 restricted, 2 denied, 3 authorized).
fn microphone_label(status: i32) -> &'static str {
    match status {
        3 => "granted",
        1 | 2 => "denied",
        _ => "not_requested",
    }
}

fn privacy_pane_url(kind: &str) -> Option<&'static str> {
    match kind {
        "microphone" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        }
        "accessibility" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        }
        "screen_recording" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn microphone_status() -> i32 {
    jargon_domain::native::microphone_access() as i32
}

fn open_privacy_pane(kind: &str) {
    if let Some(url) = privacy_pane_url(kind) {
        let _ = std::process::Command::new("/usr/bin/open").arg(url).spawn();
    }
}

fn observed_setup_permissions(app: &tauri::AppHandle, runtime: &Runtime) -> SetupPermissions {
    #[cfg(target_os = "macos")]
    let microphone = microphone_label(microphone_status());
    #[cfg(not(target_os = "macos"))]
    let microphone = "unavailable";
    let accessibility = runtime.insertion.permission_status();
    SetupPermissions {
        microphone,
        accessibility,
        paste_refused: !accessibility && insertion::paste_refused(),
        screen_recording: screenshot::screen_allowed(),
        context: runtime.context_status(app),
    }
}

/// Shows the system Screen Recording prompt the first time. macOS shows it once
/// only, so the caller deep-links to the Settings pane when this returns false.
fn request_screen_recording() -> bool {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn CGRequestScreenCaptureAccess() -> bool;
        }
        // SAFETY: a CoreGraphics call with no arguments and no preconditions.
        unsafe { CGRequestScreenCaptureAccess() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

#[tauri::command]
pub(crate) async fn setup_request_permission(
    app: tauri::AppHandle,
    runtime: tauri::State<'_, Runtime>,
    kind: String,
) -> Result<SetupPermissions, String> {
    let runtime = runtime.inner().clone();
    match kind.as_str() {
        "microphone" => {
            // Once macOS has recorded a denial it never prompts again, so the
            // same button deep-links to the Microphone pane instead.
            #[cfg(target_os = "macos")]
            if microphone_label(microphone_status()) == "denied" {
                open_privacy_pane("microphone");
                return Ok(observed_setup_permissions(&app, &runtime));
            }
            tauri::async_runtime::spawn_blocking(|| {
                request_microphone(&CancellationToken::new()).map_err(|error| error.message)
            })
            .await
            .map_err(|error| error.to_string())??
        }
        "accessibility" => {
            // Native prompt (has its own Open System Settings button) plus a
            // direct deep link so the grant is a single toggle.
            if !runtime.insertion.request_permission() {
                open_privacy_pane("accessibility");
            }
        }
        "screen_recording" => {
            // The system prompt appears once per install; afterwards (or when it was
            // dismissed) the same button opens the Screen Recording pane directly.
            if !screenshot::screen_allowed() && !request_screen_recording() {
                open_privacy_pane("screen_recording");
            }
        }
        _ => return Err("Unknown setup permission.".into()),
    }
    Ok(observed_setup_permissions(&app, &runtime))
}

/// Relaunches Jargon so a fresh process picks up an Accessibility grant macOS
/// will not apply to the running one. Goes through the normal exit path
/// (privacy purge, single-instance socket release) before restarting.
#[tauri::command]
pub(crate) fn setup_relaunch(app: tauri::AppHandle) {
    app.request_restart();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_status_maps_every_authorization_value() {
        assert_eq!(microphone_label(0), "not_requested");
        assert_eq!(microphone_label(1), "denied");
        assert_eq!(microphone_label(2), "denied");
        assert_eq!(microphone_label(3), "granted");
        assert_eq!(microphone_label(99), "not_requested");
    }

    #[test]
    fn privacy_panes_deep_link_to_the_matching_setting() {
        assert!(privacy_pane_url("microphone")
            .unwrap()
            .ends_with("Privacy_Microphone"));
        assert!(privacy_pane_url("accessibility")
            .unwrap()
            .ends_with("Privacy_Accessibility"));
        assert!(privacy_pane_url("screen_recording")
            .unwrap()
            .ends_with("Privacy_ScreenCapture"));
        assert_eq!(privacy_pane_url("screen"), None);
    }
}
