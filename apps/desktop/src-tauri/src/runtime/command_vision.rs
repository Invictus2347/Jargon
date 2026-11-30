//! Command's screen-aware decision, as pure rules so it can be tested exhaustively.
//!
//! A vision-capable model gets a screenshot of the focused window beside whatever text was read,
//! so apps with thin or no Accessibility (Word, Electron, canvases, video sites) still work. It is
//! sent without a per-image approval, and only while Screen Recording is allowed and the user has
//! turned on Command's screen access and this provider's screenshot sharing. A text-only model
//! works from text; with no usable text there is nothing for it to read, so Command stops before
//! any model call. Capability is never guessed: it comes from the
//! provider's own model metadata or the adapter's pinned, documented model, and unknown counts
//! as not vision-capable.
use super::*;

/// Shown exactly as written when Command has no usable text and the model cannot read images.
pub(crate) const VISION_REQUIRED: &str =
    "Please select a vision-capable model to use this capability.";
/// Fault code the UI maps to "Choose a vision model" (Models highlights those models).
pub(crate) const VISION_CODE: &str = "context_vision";
/// Window text shorter than this (after the title line) is a toolbar or a label, not content.
pub(crate) const THIN_BODY_CHARS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Vision {
    Yes,
    No,
    /// The provider has not said (or the list was never fetched): treated as `No`.
    Unknown,
}
impl Vision {
    pub(crate) fn capable(self) -> bool {
        self == Self::Yes
    }
}

/// Where a route's image capability comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisionSource {
    /// The adapter's pinned model, whose image input is documented (OpenAI API, OpenRouter).
    /// `true` only while the selected model is exactly that model.
    Pinned(bool),
    /// The provider's own model list for the selected model (Anthropic Models API,
    /// ChatGPT catalog); `None` when it has not said.
    Listed(Option<bool>),
    /// This Mac's models and the user's command-line tools: no image path exists.
    TextOnly,
}
pub(crate) fn vision_of(source: VisionSource) -> Vision {
    match source {
        VisionSource::Pinned(true) | VisionSource::Listed(Some(true)) => Vision::Yes,
        VisionSource::Pinned(false)
        | VisionSource::Listed(Some(false))
        | VisionSource::TextOnly => Vision::No,
        VisionSource::Listed(None) => Vision::Unknown,
    }
}

/// What a Command sends to the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandInput {
    /// Text only: the model cannot read images, or the screenshot could not be taken.
    Text,
    /// The text that was read, plus a screenshot of the same window.
    TextAndImage,
    /// No usable text; the screenshot alone.
    ImageOnly,
}

/// Why Command stops before calling the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// No usable text and a model that cannot read images.
    VisionRequired,
    /// A screenshot is needed and Screen Recording is not allowed.
    ScreenRecording,
    /// A screenshot is needed and this provider's screenshot sharing is off.
    ImageSharing,
}

/// The decision matrix: model vision x usable text x Screen Recording x screenshot sharing.
pub(crate) fn decide(
    vision: Vision,
    text_usable: bool,
    screen_recording: bool,
    image_sharing: bool,
) -> Result<CommandInput, Refusal> {
    if !vision.capable() {
        return if text_usable {
            Ok(CommandInput::Text)
        } else {
            Err(Refusal::VisionRequired)
        };
    }
    match (text_usable, screen_recording && image_sharing) {
        (true, true) => Ok(CommandInput::TextAndImage),
        (true, false) => Ok(CommandInput::Text),
        (false, true) => Ok(CommandInput::ImageOnly),
        (false, false) if !screen_recording => Err(Refusal::ScreenRecording),
        (false, false) => Err(Refusal::ImageSharing),
    }
}

pub(crate) fn refusal_fault(refusal: Refusal) -> DictationFault {
    match refusal {
        Refusal::VisionRequired => fault(VISION_CODE, VISION_REQUIRED),
        Refusal::ScreenRecording => fault("context_screen_recording", SCREEN_RECORDING_FIX),
        Refusal::ImageSharing => fault("context_provider_consent", screenshot::IMAGE_SHARING_OFF),
    }
}
/// Its own message, distinct from the vision error: the fix is a permission, not a model.
pub(crate) const SCREEN_RECORDING_FIX: &str = "Screenshots need Screen Recording. Allow Jargon in Privacy & Security \u{203a} Screen Recording, then try again.";

/// Whether window text is content worth sending, rather than a title and a few labels.
pub(crate) fn window_text_usable(text: &str) -> bool {
    let body: usize = text
        .lines()
        .filter(|line| !line.starts_with("Window: "))
        .map(|line| line.trim().chars().count())
        .sum();
    body >= THIN_BODY_CHARS
}

#[cfg(test)]
mod tests {
    use super::*;
    use CommandInput::*;
    use Vision::*;

    #[test]
    fn the_error_string_is_exactly_the_one_the_user_specified() {
        assert_eq!(
            VISION_REQUIRED,
            "Please select a vision-capable model to use this capability."
        );
        let fault = refusal_fault(Refusal::VisionRequired);
        assert_eq!(fault.message, VISION_REQUIRED);
        assert_eq!(fault.code, VISION_CODE);
    }

    /// Every cell of vision x usable text x Screen Recording x screenshot sharing.
    #[test]
    fn the_decision_matrix_is_exhaustive() {
        for vision in [Yes, No, Unknown] {
            for text in [true, false] {
                for screen in [true, false] {
                    for sharing in [true, false] {
                        let got = decide(vision, text, screen, sharing);
                        let want = match (vision, text, screen && sharing) {
                            // Rule 3: text and a text-only model proceed as before.
                            (No | Unknown, true, _) => Ok(Text),
                            // Rule 2: nothing to read and no vision: stop, whatever the permission.
                            (No | Unknown, false, _) => Err(Refusal::VisionRequired),
                            // Rule 1: a vision model always attaches the window.
                            (Yes, true, true) => Ok(TextAndImage),
                            (Yes, false, true) => Ok(ImageOnly),
                            // Rule 5: gates are kept; text still works without the screenshot.
                            (Yes, true, false) => Ok(Text),
                            (Yes, false, false) if !screen => Err(Refusal::ScreenRecording),
                            (Yes, false, false) => Err(Refusal::ImageSharing),
                        };
                        assert_eq!(
                            got, want,
                            "{vision:?} text={text} sr={screen} share={sharing}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_missing_screen_recording_grant_has_its_own_fix_distinct_from_the_vision_error() {
        let sr = decide(Yes, false, false, true).unwrap_err();
        assert_eq!(sr, Refusal::ScreenRecording);
        let fault = refusal_fault(sr);
        assert_eq!(fault.code, "context_screen_recording");
        assert_ne!(fault.message, VISION_REQUIRED);
        assert!(fault.message.contains("Screen Recording"));
        // The gate in `command_gate` words the same fix the same way.
        assert_eq!(
            fault.message,
            contextual::command_gate(contextual::CommandGates {
                enabled: true,
                screenshot: true,
                model: true,
                accessibility: true,
                screen_recording: false,
            })
            .unwrap_err()
            .message
        );
        // A model that cannot read images is never told to grant Screen Recording.
        assert_eq!(
            decide(No, false, false, false),
            Err(Refusal::VisionRequired)
        );
    }

    #[test]
    fn unknown_capability_is_treated_as_text_only() {
        assert!(!Unknown.capable() && !No.capable() && Yes.capable());
        assert_eq!(vision_of(VisionSource::Listed(None)), Unknown);
        assert_eq!(vision_of(VisionSource::Listed(Some(false))), No);
        assert_eq!(vision_of(VisionSource::Listed(Some(true))), Yes);
        assert_eq!(vision_of(VisionSource::Pinned(true)), Yes);
        assert_eq!(vision_of(VisionSource::Pinned(false)), No);
        assert_eq!(vision_of(VisionSource::TextOnly), No);
    }

    #[test]
    fn title_and_labels_are_not_usable_window_text() {
        assert!(!window_text_usable(""));
        assert!(!window_text_usable("Window: Untitled - Word"));
        assert!(!window_text_usable(
            "Window: Draft\nFile\nEdit\nView\nInsert"
        ));
        let body = "Revenue grew twelve percent over the quarter, led by renewals.";
        assert!(window_text_usable(&format!("Window: Draft\n{body}")));
        // The title line does not count toward the body.
        assert!(!window_text_usable(&format!(
            "Window: {}",
            "a very long title ".repeat(10)
        )));
    }
}
