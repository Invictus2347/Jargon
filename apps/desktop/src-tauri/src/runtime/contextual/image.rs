//! The window screenshot of a Command session and the text paired with it.
use super::*;

/// How the window screenshot of a Command session is taken.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ImageMode {
    /// The Screenshot source: reviewed and approved per image in Jargon.
    Reviewed,
    /// Beside the text that was read: covered by the provider's standing screenshot sharing.
    WithText,
    /// No text could be read: the screenshot is the whole source.
    Only,
}
/// What must still hold when a Command takes its window screenshot.
#[derive(Debug, Clone, Copy)]
pub(in crate::runtime) struct ScreenshotGate {
    /// "Let Command read the screen" is on.
    pub(in crate::runtime) screen_access: bool,
    /// The settings are still those of the press.
    pub(in crate::runtime) settings_unchanged: bool,
    /// The provider's screenshot sharing is on.
    pub(in crate::runtime) image_sharing: bool,
}
/// Why a Command screenshot was not taken: a refusal keeps its fault code so the UI offers the
/// specific fix; only a capture that was allowed and still failed is `Failed`.
#[derive(Debug)]
pub(in crate::runtime) enum CaptureError {
    Refused(DictationFault),
    Failed(String),
}
impl From<String> for CaptureError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}
impl From<&str> for CaptureError {
    fn from(message: &str) -> Self {
        Self::Failed(message.into())
    }
}
impl From<authority::SessionUnavailable> for CaptureError {
    fn from(error: authority::SessionUnavailable) -> Self {
        Self::Failed(error.into())
    }
}
impl From<CaptureError> for ContextFailure {
    fn from(error: CaptureError) -> Self {
        match error {
            CaptureError::Refused(failure) => Self(failure),
            CaptureError::Failed(message) => message.into(),
        }
    }
}
/// Whether a Command may take its window screenshot at this moment. With Command's screen access
/// and the provider's screenshot sharing both on, the screenshot goes with the request without a
/// per-image approval, so both must still hold, under the settings of the press, when the image
/// is taken. Otherwise nothing is captured.
pub(in crate::runtime) fn screenshot_gate(g: ScreenshotGate) -> Result<(), CaptureError> {
    let refuse = |code, message| Err(CaptureError::Refused(fault(code, message)));
    if !g.screen_access {
        return refuse("context_setup", SCREEN_ACCESS_OFF);
    }
    if !g.settings_unchanged {
        return refuse("context_unavailable", SETUP_CHANGED);
    }
    if !g.image_sharing {
        return refuse(
            "context_provider_consent",
            crate::runtime::screenshot::IMAGE_SHARING_OFF,
        );
    }
    Ok(())
}
/// The failure of a Command whose app shares no readable text and whose screenshot was not
/// taken: a refusal keeps its own fix, and a failed capture says what happened.
pub(super) fn no_text_failure(error: CaptureError) -> ContextFailure {
    match error {
        CaptureError::Refused(failure) => ContextFailure(failure),
        CaptureError::Failed(reason) => ContextFailure(fault(
            "context_unavailable",
            &format!(
                "This app shares no readable text, and its window could not be captured: {reason}"
            ),
        )),
    }
}
impl Runtime {
    /// Reads the window text of the same foreground source just before the screenshot, for
    /// routes that take an image. Strictly best effort and consent-gated like any screen text:
    /// every failure leaves the screenshot alone, and nothing is retried in the background.
    pub(super) fn capture_paired_text(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
    ) -> bool {
        let allowed =
            self.contextual_text_consent(app).is_ok() && self.insertion.permission_status();
        if context_plan(ContextualSource::Screenshot, allowed) != ContextPlan::ImageWithText {
            return false;
        }
        let Ok(source) = SourceLease::bind() else {
            return false;
        };
        let Ok(connection) = self.context_connection(app) else {
            return false;
        };
        let deadline = Instant::now() + std::time::Duration::from_millis(900);
        let work = {
            let Ok(mut a) = self.authority() else {
                return false;
            };
            if !a.coordinator.is_current(key) || a.cancellation.is_cancelled() {
                return false;
            }
            a.window.grant = Some(connection.clone());
            a.window.policy = a
                .window
                .policy
                .clone()
                .with_render_bytes(self.render_budget());
            let consent = a.window.consent(Some(&connection));
            let policy = a.window.policy.clone();
            match a.window.state.begin_session_capture(
                key,
                jargon_insertion::window_context::WindowMode::Jargonize,
                policy,
                consent,
            ) {
                Ok(work) => work,
                Err(_) => {
                    a.window.clear();
                    return false;
                }
            }
        };
        let ax_started = Instant::now();
        let result = work.run_before_while(deadline, &|| start.current(app) && source.current());
        jargon_latency::record(jargon_latency::Span::ContextAx, ax_started);
        let latest = self.context_connection(app);
        let Ok(mut a) = self.authority() else {
            return false;
        };
        let ready = latest.as_ref().is_ok_and(|latest| *latest == connection)
            && source.current()
            && a.coordinator.is_current(key)
            && !a.cancellation.is_cancelled()
            && {
                let consent = a.window.consent(latest.as_ref().ok());
                let policy = a.window.policy.clone();
                a.window
                    .state
                    .finish_capture(result, key, &policy, consent.as_ref())
                    .is_ok_and(|view| {
                        view.phase == jargon_domain::window_context::WindowContextPhase::Ready
                    })
            };
        if !ready {
            a.window.clear();
        }
        ready
    }
    pub(super) fn capture_contextual_image(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
    ) -> Result<String, CaptureError> {
        // Text first: both reads must come from the source that is still in front.
        let paired = self.capture_paired_text(app, key, start);
        let result = self.capture_contextual_image_only(app, key, start, ImageMode::Reviewed);
        if result.is_err() && paired {
            if let Ok(mut a) = self.authority() {
                a.window.clear();
            }
        }
        result.map(|label| {
            if paired {
                label.replace("screenshot", "screenshot + window text")
            } else {
                label
            }
        })
    }
    pub(super) fn capture_contextual_image_only(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        start: &ContextualStart,
        mode: ImageMode,
    ) -> Result<String, CaptureError> {
        use std::sync::atomic::Ordering;
        let (profile, facts, cancel) = {
            let mut a = self.authority()?;
            if !a.coordinator.is_current(key) || a.cancellation.is_cancelled() {
                return Err("Context capture cancelled.".into());
            }
            // The capture admission in these facts requires the provider's screenshot sharing,
            // as sending does: a Command screenshot is taken only to be sent.
            let (profile, facts) = self.screenshot_facts(app, &a)?;
            let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
            screenshot_gate(ScreenshotGate {
                screen_access: settings.preferences.contextual_capture_enabled,
                settings_unchanged: settings.revision == start.revision,
                image_sharing: facts.image_consent,
            })?;
            let cancel = app
                .try_state::<crate::shell::Shell>()
                .ok_or("Native shell unavailable.")?
                .context_capture_cancellation(
                    start.shell_epoch.ok_or("Context capture was cancelled.")?,
                )?;
            a.image.pending = Some(cancel.clone());
            a.image.session = Some(key.clone());
            a.image.requested = true;
            (profile, facts, cancel)
        };
        let capture_started = Instant::now();
        let lease_id = uuid::Uuid::new_v4().to_string();
        let mut broker = jargon_domain::image_context::ImageBroker::default();
        // Any ordinary app's focused window; secure contexts are refused on bind.
        let admissions = [jargon_domain::image_context::SourceAdmission::ordinary_apps()];
        let result = broker.capture_native(key.clone(), &profile, &facts, &admissions, &cancel);
        jargon_latency::record(jargon_latency::Span::ContextScreenshot, capture_started);
        let mut a = self.authority()?;
        if !a.coordinator.is_current(key)
            || a.cancellation.is_cancelled()
            || cancel.load(Ordering::Acquire)
        {
            broker.clear();
            return Err("Context capture cancelled.".into());
        }
        let current = self.screenshot_facts(app, &a)?;
        if current.0 != profile || current.1.permission_revision != facts.permission_revision {
            broker.clear();
            return Err("Image model or permissions changed.".into());
        }
        let preview = result.map_err(|_| {
            "Screenshot unavailable for this source, model or permission. Enter a message manually."
                .to_string()
        })?;
        a.image.pending = None;
        a.image.lease_id = Some(lease_id.clone());
        a.image.broker = broker;
        match mode {
            ImageMode::Reviewed => {
                a.image.notice =
                    "Review the actual image and approve its processing separately before composing."
                        .into();
            }
            // A Command composes right after dictation: the provider's standing screenshot
            // sharing is the consent, and `prepare_screenshot` approves this exact image.
            ImageMode::WithText | ImageMode::Only => {
                a.image.auto = true;
                a.image.notice =
                    "This Command's window screenshot is sent with your request.".into();
                if mode == ImageMode::Only {
                    // No window text: the spoken instruction is the whole response choice.
                    a.image.reply = Some((
                        jargon_compose::ReplyStance::Custom,
                        Some(jargon_compose::SPOKEN_STANCE.into()),
                    ));
                }
            }
        }
        drop(a);
        // A screenshot beside text joins a capture that `capture_contextual_session` finished.
        if mode != ImageMode::WithText {
            self.finish_contextual_capture(app, key, start, mode == ImageMode::Only)?;
        }
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep_until((capture_started + Duration::from_secs(60)).into()).await;
            if let Ok(mut a) = rt.authority() {
                if a.image.lease_id.as_ref() == Some(&lease_id) {
                    a.invalidate_screenshot();
                    a.composition.clear();
                }
            }
            rt.publish(&handle);
        });
        Ok(if mode == ImageMode::Reviewed {
            format!(
                "Jargon · screenshot · {} · awaiting image approval",
                preview.source_app
            )
        } else {
            format!("Jargon · screenshot · {}", preview.source_app)
        })
    }
}
