//! The checks a Command press passes before it may record, and what it reads from the screen.
use super::*;

/// Facts a Command press needs before it may record, checked in the order the
/// user would fix them. Each failure carries a fault code the UI maps to a fix.
#[derive(Debug, Clone, Copy)]
pub(in crate::runtime) struct CommandGates {
    pub(in crate::runtime) enabled: bool,
    pub(in crate::runtime) screenshot: bool,
    pub(in crate::runtime) model: bool,
    pub(in crate::runtime) accessibility: bool,
    pub(in crate::runtime) screen_recording: bool,
}
pub(in crate::runtime) const NO_MODEL: &str = "Command needs a text model, and none is connected. Connect one in Providers, then press the Command shortcut again.";
pub(super) const SCREEN_ACCESS_OFF: &str = "Command reads the screen only when \u{201c}Use what\u{2019}s on screen\u{201d} is on. Turn it on in Settings \u{203a} General.";
pub(in crate::runtime) fn command_gate(g: CommandGates) -> Result<(), DictationFault> {
    if !g.enabled {
        return Err(fault("context_setup", SCREEN_ACCESS_OFF));
    }
    if !g.model {
        return Err(fault("context_model", NO_MODEL));
    }
    if g.screenshot && !g.screen_recording {
        return Err(fault(
            "context_screen_recording",
            command_vision::SCREEN_RECORDING_FIX,
        ));
    }
    if !g.screenshot && !g.accessibility {
        return Err(fault("context_accessibility","Command reads selected and window text through Accessibility. Allow Jargon in Privacy & Security \u{203a} Accessibility, then try again."));
    }
    Ok(())
}
/// What a Command press reads from the screen, decided from the user's chosen source and
/// the consents and permissions that already hold. Nothing here widens a gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime) enum ContextPlan {
    /// Text read through Accessibility. When the model reads images and the provider's screenshot
    /// sharing is on, the press also sends the window screenshot without a per-image approval
    /// (see `command_vision::decide`); otherwise it sends text alone.
    Text,
    /// The screenshot the user will review, plus the window text read from the same moment,
    /// so exact names and wording come from text and layout from the image.
    ImageWithText,
    /// The screenshot alone: window text is not consented to, or Accessibility is off.
    ImageOnly,
}
pub(in crate::runtime) fn context_plan(
    source: ContextualSource,
    text_allowed: bool,
) -> ContextPlan {
    match (source, text_allowed) {
        (ContextualSource::ReadableText, _) => ContextPlan::Text,
        (ContextualSource::Screenshot, true) => ContextPlan::ImageWithText,
        (ContextualSource::Screenshot, false) => ContextPlan::ImageOnly,
    }
}
/// Window failures that mean the app exposed no readable text, as opposed to a refusal (a
/// secure source, missing permission) or a cancellation. Only these may fall back to a
/// screenshot, which then needs the same image consent as any screenshot.
pub(in crate::runtime) fn thin_ax(
    error: Option<jargon_insertion::window_context::WindowError>,
) -> bool {
    use jargon_insertion::window_context::WindowError as E;
    matches!(
        error,
        Some(E::EmptyWindow | E::UnsupportedWindow | E::Deadline)
    )
}
/// What a Command's model may be given besides text, read once per press.
#[derive(Clone, Copy)]
pub(super) struct PressFacts {
    pub(super) vision: command_vision::Vision,
    pub(super) screen_recording: bool,
    pub(super) image_sharing: bool,
}
