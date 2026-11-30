//! Native pre-recording context entry (the Command shortcut). One session, one frozen
//! source, no settings mutation. The result is pasted at the cursor of the app focused
//! at the shortcut, unless "Review before inserting" is on.
use super::*;
use jargon_domain::model_capabilities::{FeatureStage, ModelFeature};
use jargon_domain::selection_context::SelectionConnection;
use jargon_vault::{ContextualSource, Mode, Preferences};

use super::command_vision::{self, CommandInput};

mod gates;
mod image;
mod sharing;
mod source;
pub(super) use gates::*;
pub(super) use image::*;
pub(super) use sharing::*;
pub(super) use source::*;

#[derive(Default)]
pub(super) struct ContextualHost {
    session: Option<DictationKey>,
    source: Option<ContextualSource>,
    /// Session-bound copy of "Review before inserting" being off at the shortcut.
    insert: bool,
    /// No text could be read from the window: the screenshot alone is the source.
    image_only: bool,
}
/// A Command failure that carries its fault code, so the UI offers the specific fix and the pill
/// shows its error state. Plain messages keep the generic `context_unavailable` code.
#[derive(Debug)]
pub(super) struct ContextFailure(pub(super) DictationFault);
impl From<String> for ContextFailure {
    fn from(message: String) -> Self {
        Self(fault("context_unavailable", &message))
    }
}
impl From<&str> for ContextFailure {
    fn from(message: &str) -> Self {
        Self(fault("context_unavailable", message))
    }
}
impl From<DictationFault> for ContextFailure {
    fn from(failure: DictationFault) -> Self {
        Self(failure)
    }
}
const SETUP_CHANGED: &str = "Context setup changed. Invoke the shortcut again explicitly.";
impl From<authority::SessionUnavailable> for ContextFailure {
    fn from(error: authority::SessionUnavailable) -> Self {
        Self::from(String::from(error))
    }
}
impl ContextualHost {
    /// True while a Command session whose source is the screenshot is active.
    pub(super) fn is_screenshot(&self, key: &DictationKey) -> bool {
        self.active(key) && self.source == Some(ContextualSource::Screenshot)
    }
    /// A readable-text session composes straight after dictation: the user picked the
    /// source by selecting or focusing it and spoke the instruction. A screenshot
    /// session still stops for the image preview and approval.
    pub(super) fn composes_after_dictation(&self, key: &DictationKey) -> bool {
        self.active(key) && self.source == Some(ContextualSource::ReadableText)
    }
    /// The Command result for this session is pasted at the cursor, not reviewed.
    pub(super) fn inserts(&self, key: &DictationKey) -> bool {
        self.composes_after_dictation(key) && self.insert
    }
    /// A Command whose window had no readable text: the spoken instruction and the
    /// screenshot are all it has, and it still composes straight after dictation.
    pub(super) fn composes_image_only(&self, key: &DictationKey) -> bool {
        self.composes_after_dictation(key) && self.image_only
    }
    pub(super) fn clear(&mut self) {
        self.session = None;
        self.source = None;
        self.insert = false;
        self.image_only = false;
    }
    pub(super) fn active(&self, key: &DictationKey) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.session_id == key.session_id && s.generation == key.generation)
    }
    pub(super) fn preferences(&self, key: &DictationKey, prefs: &Preferences) -> Preferences {
        let mut result = prefs.clone();
        if self.active(key) {
            result.mode = Mode::Jargon;
            result.context_enabled = true;
        }
        result
    }
}
#[derive(Clone)]
pub(super) struct ContextualStart {
    revision: u64,
    source: ContextualSource,
    shell_epoch: Option<u64>,
}
impl ContextualStart {
    pub(super) fn current(&self, app: &tauri::AppHandle) -> bool {
        self.shell_epoch.is_some()
            && app
                .try_state::<crate::shell::Shell>()
                .and_then(|s| s.context_capture_epoch())
                == self.shell_epoch
    }
}
impl Runtime {
    pub(crate) fn start_contextual(
        &self,
        app: &tauri::AppHandle,
    ) -> Result<DictationSnapshot, DictationFault> {
        let settings = app
            .state::<crate::settings::SettingsState>()
            .snapshot()
            .map_err(|e| fault("settings", &e))?;
        let prefs = &settings.preferences;
        let screenshot = prefs.contextual_source == ContextualSource::Screenshot;
        command_gate(CommandGates {
            enabled: prefs.contextual_capture_enabled,
            screenshot,
            // The bundled model connects when it loads; its own admission reports a missing download.
            model: self.is_bundled() || self.rewrite_connection().is_ok(),
            accessibility: screenshot || self.insertion.permission_status(),
            screen_recording: !screenshot || crate::runtime::screenshot::screen_allowed(),
        })?;
        {
            let a = self.authority()?;
            if a.workers > 0
                || matches!(
                    a.coordinator.snapshot().phase,
                    DictationPhase::RequestingPermission
                        | DictationPhase::LoadingModel
                        | DictationPhase::Arming
                        | DictationPhase::Recording
                        | DictationPhase::Transcribing
                        | DictationPhase::Ready
                )
            {
                return Err(fault(
                    "busy",
                    "Finish or dismiss the current session before choosing another source.",
                ));
            }
            if prefs.contextual_source == ContextualSource::Screenshot {
                let (profile, facts) = self
                    .screenshot_facts(app, &a)
                    .map_err(|e| fault("context_unavailable", &e))?;
                jargon_domain::model_capabilities::FrozenFeaturePermit::admit(
                    ModelFeature::ScreenshotUnderstanding,
                    FeatureStage::Capture,
                    Some(&profile),
                    &facts,
                )
                .map_err(|d| fault("context_unavailable", &d.repair_actions.join(" ")))?;
                if !facts.image_consent {
                    return Err(fault(
                        "context_provider_consent",
                        crate::runtime::screenshot::IMAGE_SHARING_OFF,
                    ));
                }
            } else {
                // Actual capability/source/permission facts, never manufactured qualification.
                self.admit_model_feature(
                    app,
                    &a,
                    ModelFeature::SelectedTextReply,
                    FeatureStage::Capture,
                )
                .map_err(|e| fault("context_unavailable", &e))?;
            }
        }
        if prefs.contextual_source == ContextualSource::ReadableText {
            let (_, sharing) = self
                .context_sharing(app)
                .map_err(|e| fault("context_unavailable", &e))?;
            if let Some(failure) = consent_fault(sharing) {
                return Err(failure);
            }
        }
        self.dispatch_with_contextual(
            app,
            DictationCommand::Start {
                device_id: prefs.input_device_id.clone(),
                literal: false,
            },
            Some(ContextualStart {
                revision: settings.revision,
                source: prefs.contextual_source,
                shell_epoch: app
                    .try_state::<crate::shell::Shell>()
                    .and_then(|s| s.context_capture_epoch()),
            }),
        )
    }
    /// The Command capture. Reads the selection, else the window, and decides from the model's
    /// vision, the text it found, Screen Recording and screenshot sharing what the model gets:
    /// text, text plus a screenshot of the same window, or the screenshot alone. When there is
    /// nothing to read and the model cannot read images it stops here, before any recording or
    /// model call, with a fault the pill shows as an error and the UI maps to a fix.
    pub(super) fn capture_contextual_session(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
    ) -> Result<String, ContextFailure> {
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        if !start.current(app)
            || settings.revision != start.revision
            || !settings.preferences.contextual_capture_enabled
            || settings.preferences.contextual_source != start.source
        {
            return Err(SETUP_CHANGED.into());
        }
        if start.source == ContextualSource::Screenshot {
            return Ok(self.capture_contextual_image(app, key, start)?);
        }
        self.contextual_text_consent(app)?;
        // The model facts of this press, read once: they admit reading text and say whether the
        // model may also get the window screenshot. The screenshot is gated again when it is taken.
        let press = {
            let a = self.authority()?;
            let (profile, facts) = self.model_facts(app, &a, true)?;
            jargon_domain::model_capabilities::FrozenFeaturePermit::admit(
                ModelFeature::SelectedTextReply,
                FeatureStage::Capture,
                profile.as_ref(),
                &facts,
            )
            .map_err(|d| d.repair_actions.join(" "))?;
            PressFacts {
                vision: self.vision_support(),
                screen_recording: facts.screen_recording_allowed,
                image_sharing: facts.image_consent,
            }
        };
        // Selection first, then window text; each read is separately bounded to 750 ms.
        let deadline = Instant::now() + std::time::Duration::from_millis(1200);
        let source = SourceLease::bind()?;
        let connection = self.context_connection(app)?;
        let work = {
            let mut a = self.authority()?;
            if !a.coordinator.is_current(key) || a.cancellation.is_cancelled() {
                return Err("Context capture cancelled.".into());
            }
            a.selection.grant = Some(connection.clone());
            let consent = a.selection.consent(Some(&connection));
            let policy = a.selection.policy.clone();
            a.selection
                .state
                .begin_session_capture(
                    key,
                    jargon_insertion::selection_context::SelectionMode::Jargonize,
                    policy,
                    consent,
                )
                .map_err(|e| e.message().to_string())?
        };
        let ax_started = Instant::now();
        let result = work.run_before_while(deadline, &|| start.current(app) && source.current());
        jargon_latency::record(jargon_latency::Span::ContextAx, ax_started);
        if !source.current() || Instant::now() >= deadline {
            return Err(
                "Context source changed or collection timed out. Enter the message manually."
                    .into(),
            );
        }
        self.contextual_text_consent(app)?;
        let latest = self.context_connection(app)?;
        let view = {
            let mut a = self.authority()?;
            if !a.coordinator.is_current(key)
                || a.cancellation.is_cancelled()
                || latest != connection
            {
                return Err("Context capture cancelled or connection changed.".into());
            }
            let consent = a.selection.consent(Some(&latest));
            let policy = a.selection.policy.clone();
            a.selection
                .state
                .finish_capture(result, key, &policy, consent.as_ref())
                .map_err(|e| e.message().to_string())?
        };
        let label = if view.phase == jargon_domain::selection_context::SelectionContextPhase::Ready
        {
            let app = view
                .preview
                .as_ref()
                .map(|p| p.source_app.as_str())
                .unwrap_or("source");
            format!("Jargon · selected text · {app} · {}", connection.model)
        } else if view.error
            == Some(jargon_insertion::selection_context::SelectionError::EmptySelection)
        {
            match self.window_text_fallback(app, key, start, &source, deadline, press)? {
                Fallback::Text(label) => label,
                Fallback::ImageOnly(label) => return Ok(label),
            }
        } else {
            return Err(view
                .error_message
                .unwrap_or("Readable source unavailable. Enter a message manually.".into())
                .into());
        };
        let (snapshot, from_selection) = self.freeze_reply_source(app, key, start)?;
        // What the model gets. The user's selection is always content; window text counts only
        // when it is more than a title and a few labels. A text-only model with nothing usable
        // stops here, before recording, and nothing can be pasted.
        let usable = from_selection || command_vision::window_text_usable(&snapshot.text);
        let input = command_vision::decide(
            press.vision,
            usable,
            press.screen_recording,
            press.image_sharing,
        )
        .map_err(command_vision::refusal_fault)?;
        // Source text is available for choosing one current message; no span or
        // response stance is inferred. Compose remains blocked until review.
        let source_id = snapshot.context_id.clone();
        self.bind_native_reply_source(app, key.clone(), snapshot)?;
        self.finish_contextual_capture(app, key, start, false)?;
        // A vision model also gets the window as a screenshot, covered by the provider's
        // standing screenshot sharing. Thin text and the screenshot go together. If the
        // screenshot cannot be taken the text still stands, so the Command proceeds on text.
        // Whether the request carries it is shown once the request is prepared, not here.
        if matches!(input, CommandInput::TextAndImage | CommandInput::ImageOnly)
            && self
                .capture_contextual_image_only(app, key, start, ImageMode::WithText)
                .is_err()
        {
            if let Ok(mut a) = self.authority() {
                a.image.clear();
            }
        }
        self.expire_reply_source(app, key, source_id)?;
        Ok(label)
    }
    fn finish_contextual_capture(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
        image_only: bool,
    ) -> Result<(), String> {
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let mut a = self.authority()?;
        if !a.coordinator.is_current(key)
            || a.cancellation.is_cancelled()
            || settings.revision != start.revision
            || start.shell_epoch.is_none()
            || app
                .try_state::<crate::shell::Shell>()
                .and_then(|s| s.context_capture_epoch())
                != start.shell_epoch
        {
            return Err(
                "Context source or settings changed. Invoke the shortcut again explicitly.".into(),
            );
        }
        a.contextual.session = Some(key.clone());
        a.contextual.source = Some(start.source);
        a.contextual.image_only = image_only;
        // Settings revision was just checked equal to the shortcut's, so this is that press's choice.
        a.contextual.insert = !settings.preferences.command_review_before_insert;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
