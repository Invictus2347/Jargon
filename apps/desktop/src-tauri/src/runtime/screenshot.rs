//! Native screenshot capture and per-image egress review, separate from text consent.
use super::*;
use jargon_domain::{
    image_context::{ImageAttachment, ImageBroker, ImageError, SourceAdmission},
    model_capabilities::{AvailabilityFacts, ModelCapabilityProfile},
    screenshot::*,
};
use std::sync::atomic::{AtomicBool, Ordering};
#[derive(Default)]
pub(super) struct ScreenshotHost {
    pub(super) broker: ImageBroker,
    pub(super) session: Option<DictationKey>,
    pub(super) attachment: Option<ImageAttachment>,
    pub(super) grant: Option<ImageGrant>,
    pub(super) reply: Option<(jargon_compose::ReplyStance, Option<String>)>,
    pub(super) requested: bool,
    pub(super) pending: Option<Arc<AtomicBool>>,
    pub(super) lease_id: Option<String>,
    pub(super) notice: String,
    /// A Command's own window screenshot: no review step, approved from the provider's
    /// standing screenshot sharing when the request is prepared.
    pub(super) auto: bool,
}
impl ScreenshotHost {
    pub(super) fn invalidate(&mut self) {
        if let Some(cancel) = self.pending.take() {
            cancel.store(true, Ordering::Release);
        }
        self.broker.clear();
        self.attachment = None;
        self.grant = None;
        self.reply = None;
        self.lease_id = None;
        self.auto = false;
        if self.requested {
            self.notice = "Screenshot context changed or expired. Explicitly recapture, or omit it before composing.".into();
        }
    }
    pub(super) fn clear(&mut self) {
        self.invalidate();
        self.session = None;
        self.requested = false;
        self.notice.clear();
    }
    pub(super) fn requested_for(&self, key: &DictationKey) -> bool {
        self.requested
            && self
                .session
                .as_ref()
                .is_some_and(|k| k.session_id == key.session_id && k.generation == key.generation)
    }
}
pub(super) fn screen_allowed() -> bool {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn CGPreflightScreenCaptureAccess() -> bool;
        }
        // SAFETY: a CoreGraphics call with no arguments and no preconditions.
        unsafe { CGPreflightScreenCaptureAccess() }
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
/// Shown before any capture when the provider's image sharing is off: no image is
/// taken that could not be sent.
pub(super) const IMAGE_SHARING_OFF: &str =
    "Turn on \u{201c}Screenshots of your focused window\u{201d} for this provider in Providers first (for ChatGPT, allow sharing in Settings \u{203a} General).";
fn safe_error(error: ImageError) -> String {
    match error {
        ImageError::Expired => "The screenshot expired. Capture a fresh source explicitly.",
        ImageError::SourceChanged => "The source window or permission changed. Choose it again.",
        ImageError::ImageConsentRequired => {
            "Approve image processing separately for this image and connection."
        }
        ImageError::PreviewRequired => "Review and confirm the actual image before composing.",
        _ => "Jargon couldn\u{2019}t capture that window. It needs Screen Recording and a rewriter that takes images, and never captures password fields or password managers.",
    }
    .into()
}
impl Runtime {
    pub(super) fn screenshot_facts(
        &self,
        app: &tauri::AppHandle,
        a: &Authority,
    ) -> Result<(ModelCapabilityProfile, AvailabilityFacts), String> {
        let (profile, mut facts) = self.model_facts(app, a, false)?;
        let profile = profile.ok_or("Connect a rewriter in Providers first.")?;
        facts.screen_recording_allowed = screen_allowed();
        Ok((profile, facts))
    }
    fn image_proposal(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
    ) -> Result<ImageGrant, String> {
        let preview = a
            .image
            .broker
            .preview(key, Instant::now())
            .map_err(safe_error)?;
        let (profile, facts) = self.screenshot_facts(app, a)?;
        Ok(ImageGrant {
            image_id: preview.image_id,
            profile_id: profile.id,
            profile_revision: profile.revision,
            binding: profile.binding,
            consent_revision: facts.consent_revision,
            permission_revision: facts.permission_revision,
            generation: key.generation,
        })
    }
    /// Confirms the captured window image and grants it for the current connection. Only a
    /// Command's own screenshot is approved this way; the screenshot source never is.
    fn approve_command_image(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
    ) -> Result<(), String> {
        let (_, facts) = self.screenshot_facts(app, a)?;
        if !facts.image_consent {
            return Err(IMAGE_SHARING_OFF.into());
        }
        let now = Instant::now();
        let preview = a.image.broker.preview(key, now).map_err(safe_error)?;
        a.image
            .broker
            .confirm_preview(key, &preview.image_id, now)
            .map_err(safe_error)?;
        let proposal = self.image_proposal(app, a, key)?;
        a.image.grant = Some(proposal);
        Ok(())
    }
    pub(super) fn screenshot_view(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> Result<ScreenshotView, String> {
        let mut a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        let proposal = self.image_proposal(app, &mut a, key).ok();
        if a.image
            .grant
            .as_ref()
            .is_some_and(|g| Some(g) != proposal.as_ref())
        {
            a.image.invalidate();
            a.composition.clear();
        }
        let preview = a.image.broker.preview(key, Instant::now()).ok();
        let granted = proposal.is_some() && a.image.grant.as_ref() == proposal.as_ref();
        Ok(ScreenshotView {
            snapshot: a.coordinator.snapshot(),
            preview,
            grant_proposal: proposal,
            consent_granted: granted,
            requested: a.image.requested_for(key),
            notice: if a.image.notice.is_empty() {
                "Focus the window you want, then choose \u{201c}Use focused window screenshot\u{201d} in the Jargon menu. You approve each image before it is sent.".into()
            } else {
                a.image.notice.clone()
            },
            reply_stance: a.image.reply.as_ref().map(|v| v.0),
        })
    }
    pub(super) fn prepare_screenshot(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
        request: &mut jargon_compose::ComposeRequestV1,
    ) -> Result<Option<jargon_compose::ComposeRequestV2>, String> {
        if !a.image.requested_for(key) {
            return Ok(None);
        }
        let auto = a.image.auto;
        if !self.vision_support().capable() {
            // The model changed to one that cannot read images since the screenshot was taken.
            let image_only = a.contextual.composes_image_only(key);
            a.image.clear();
            return if auto && !image_only {
                Ok(None)
            } else {
                Err(command_vision::VISION_REQUIRED.into())
            };
        }
        if auto {
            // A Command's window screenshot. The provider's standing screenshot sharing is the
            // consent (checked below like any image); the user already chose to run Command on
            // this window, and nothing waits for a click. If the image cannot be sent, a
            // Command that also has text goes on with the text alone, and one that has
            // nothing else stops with the reason.
            if let Err(reason) = self.approve_command_image(app, a, key) {
                let image_only = a.contextual.composes_image_only(key);
                a.image.clear();
                return if image_only { Err(reason) } else { Ok(None) };
            }
            // Text and screenshot go together: the screenshot only supports the text task.
            if !a.contextual.composes_image_only(key) {
                a.image.reply = None;
            } else {
                request.controls.capability_mode = jargon_compose::CapabilityMode::Off;
                request.capabilities.clear();
            }
        }
        let proposal = self.image_proposal(app, a, key)?;
        if a.image.grant.as_ref() != Some(&proposal) {
            return Err("Approve this image for the current connection first.".into());
        }
        let (profile, mut facts) = self.screenshot_facts(app, a)?;
        // Two consents: this image's approval (checked above) and the provider's standing
        // image sharing (in `facts`). Neither is ever assumed here.
        if !facts.image_consent {
            return Err(IMAGE_SHARING_OFF.into());
        }
        facts.preview_confirmed = true;
        let attachment = a
            .image
            .broker
            .dispatch(key, &proposal.image_id, &profile, &facts, Instant::now())
            .map_err(safe_error)?;
        request.identity.schema_version = 2;
        let e = &attachment.evidence;
        let metadata = jargon_compose::ImageEvidenceV2 {
            image_id: e.image_id.clone(),
            mime: e.mime.into(),
            width: e.width,
            height: e.height,
            byte_count: e.byte_count,
            preprocessing_revision: e.preprocessing_revision.into(),
            capability_profile_id: e.profile_id.clone(),
            capability_profile_revision: e.profile_revision,
            consent_revision: e.consent_revision,
        };
        // The window text read beside the screenshot travels with its reply facts, so the
        // reply names the same message the text does.
        let has_window_text = request.evidence.iter().any(|e| e.method == "window_ax");
        let reply = a
            .image
            .reply
            .as_ref()
            .map(|(stance, custom)| jargon_compose::ImageReplyTask {
                image_id: e.image_id.clone(),
                user_response_instruction: request.request.text.clone(),
                stance: *stance,
                custom_stance: custom.clone(),
                grounding: a.window.grounding.clone().filter(|_| has_window_text),
                destination: a.window.destination.clone().filter(|_| has_window_text),
            });
        if reply.is_some() {
            request.request.intent = jargon_compose::Intent::FluentWriting;
        }
        let v2 = jargon_compose::ComposeRequestV2 {
            text: request.clone(),
            image_evidence: Some(metadata),
            capability_profile_revision: profile.revision,
            image_reply: reply,
        };
        a.image.attachment = Some(attachment);
        Ok(Some(v2))
    }
    pub(super) fn validate_screenshot(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
    ) -> Result<(), String> {
        if !a.image.requested_for(key) {
            return Ok(());
        }
        let proposal = self.image_proposal(app, a, key)?;
        if a.image.grant.as_ref() != Some(&proposal) {
            return Err("Image processing consent changed.".into());
        }
        let attachment = a
            .image
            .attachment
            .as_ref()
            .ok_or("Capture a fresh image before retrying.")?;
        if attachment.is_cancelled() || attachment.evidence.image_id != proposal.image_id {
            return Err("The screenshot expired or changed.".into());
        }
        a.image
            .broker
            .validate_source(key, &proposal.image_id, Instant::now())
            .map_err(safe_error)
    }
    pub(crate) fn capture_screenshot(&self, app: &tauri::AppHandle) -> Result<(), String> {
        let reservation = self.reserve_maintenance()?;
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let (key, profile, facts, cancel) = {
            let mut a = self.authority()?;
            if a.mapping_options.literal {
                return Err("Literal does not capture screenshot context.".into());
            }
            let previous = a.coordinator.snapshot().session.ok_or(
                "Create a question or reply instruction first, then focus the source window.",
            )?;
            a.coordinator
                .text(&previous, false)
                .map_err(|e| e.message)?;
            if a.session_preferences(&previous, &settings.preferences).mode
                != jargon_vault::Mode::Jargon
            {
                return Err("Choose Jargon mode before requesting screenshot context.".into());
            }
            let (profile, facts) = self.screenshot_facts(app, &a)?;
            if !facts.image_consent {
                return Err(IMAGE_SHARING_OFF.into());
            }
            let key = a
                .coordinator
                .revise_context(&previous)
                .map_err(|e| e.message)?;
            a.image.clear();
            a.ocr.clear();
            a.image.session = Some(key.clone());
            a.image.requested = true;
            a.image.notice =
                "Capturing the explicitly selected source. No image has been sent.".into();
            a.reply.clear();
            a.selection.clear();
            a.window.clear();
            a.invocation.revoke();
            a.preparation.clear();
            a.composition.clear();
            a.output.clear();
            let cancel = Arc::new(AtomicBool::new(false));
            a.image.pending = Some(cancel.clone());
            (key, profile, facts, cancel)
        };
        let mut broker = ImageBroker::default();
        // Any ordinary app's focused window; secure contexts are refused on bind.
        let admissions = [SourceAdmission::ordinary_apps()];
        let lease_id = uuid::Uuid::new_v4().to_string();
        let capture_started = Instant::now();
        let outcome = broker.capture_native(key.clone(), &profile, &facts, &admissions, &cancel);
        {
            let mut a = self.authority()?;
            if !a.coordinator.is_current(&key)
                || cancel.load(Ordering::Acquire)
                || a.image
                    .pending
                    .as_ref()
                    .is_none_or(|pending| !Arc::ptr_eq(pending, &cancel))
            {
                broker.clear();
                return Err("Screenshot capture was cancelled.".into());
            }
            let current = self.screenshot_facts(app, &a)?;
            if current.0 != profile || current.1.permission_revision != facts.permission_revision {
                broker.clear();
                a.image.invalidate();
                return Err("Screenshot permissions or model changed.".into());
            }
            a.image.pending = None;
            match outcome {
                Ok(_) => {
                    a.image.lease_id = Some(lease_id.clone());
                    a.image.broker = broker;
                    a.image.notice =
                        "Review the actual image and crop before approving image processing."
                            .into();
                }
                Err(error) => {
                    a.image.invalidate();
                    a.image.notice = safe_error(error);
                }
            }
        }
        drop(reservation);
        self.publish(app);
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep_until((capture_started + Duration::from_secs(60)).into()).await;
            if let Ok(mut a) = rt.authority() {
                if a.image.lease_id.as_ref() == Some(&lease_id) {
                    a.image.invalidate();
                    a.composition.clear();
                }
            }
            rt.publish(&handle);
        });
        Ok(())
    }
}
#[tauri::command]
pub fn screenshot_ipc(app: tauri::AppHandle, payload: String) -> Result<serde_json::Value, String> {
    let command: ScreenshotCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        8192,
        "Screenshot command exceeds its limit.",
        "Unsupported screenshot command.",
    )?;
    let rt = app.state::<Runtime>();
    let previous = command.session().clone();
    if matches!(command, ScreenshotCommand::Get { .. }) {
        return serde_json::to_value(rt.screenshot_view(&app, &previous)?)
            .map_err(|_| "Screenshot view unavailable.".into());
    }
    let next = {
        let mut a = rt.authority()?;
        a.coordinator
            .text(&previous, false)
            .map_err(|e| e.message)?;
        if let ScreenshotCommand::PreviewBytes { image_id, .. } = &command {
            let proposed = rt.image_proposal(&app, &mut a, &previous)?;
            if &proposed.image_id != image_id {
                return Err("The screenshot changed.".into());
            }
            let bytes = a
                .image
                .broker
                .preview_png(&previous, image_id, Instant::now())
                .map_err(safe_error)?;
            // Serialize while generation authority is held. No arbitrary paths or content input.
            let value =
                serde_json::to_value(bytes.as_slice()).map_err(|_| "Image preview unavailable.")?;
            a.image
                .broker
                .preview(&previous, Instant::now())
                .map_err(safe_error)?;
            return Ok(value);
        }
        if matches!(
            command,
            ScreenshotCommand::Revoke { .. } | ScreenshotCommand::Omit { .. }
        ) {
            a.image.invalidate();
            a.composition.clear();
            if matches!(command, ScreenshotCommand::Omit { .. }) {
                a.image.clear();
                a.ocr.clear();
                // Omitting the screenshot also omits the window text read beside it.
                a.window.clear();
            }
        } else {
            a.image
                .broker
                .validate_edit(&previous, Instant::now())
                .map_err(|_| "This image already belongs to a prepared request. Cancel or omit it before changing the task.")?;
            let proposal = rt.image_proposal(&app, &mut a, &previous)?;
            match command {
                ScreenshotCommand::Crop { image_id, crop, .. } => {
                    a.image
                        .broker
                        .crop(&previous, &image_id, crop, Instant::now())
                        .map_err(safe_error)?;
                    a.image.grant = None;
                }
                ScreenshotCommand::ConfirmPreview { image_id, .. } => a
                    .image
                    .broker
                    .confirm_preview(&previous, &image_id, Instant::now())
                    .map_err(safe_error)?,
                ScreenshotCommand::GrantImage { grant, .. } => {
                    if grant != proposal {
                        return Err("Image or model changed. Review the current disclosure.".into());
                    }
                    a.image.grant = Some(grant);
                }
                ScreenshotCommand::SetReplyStance { stance, custom, .. } => {
                    if stance == jargon_compose::ReplyStance::Unspecified {
                        return Err("Choose your response stance.".into());
                    }
                    if (stance == jargon_compose::ReplyStance::Custom) != custom.is_some()
                        || custom
                            .as_ref()
                            .is_some_and(|v| v.trim().is_empty() || v.len() > 2048)
                    {
                        return Err("Describe a bounded response stance.".into());
                    }
                    a.image.reply = Some((stance, custom));
                }
                ScreenshotCommand::Analyze { .. } => a.image.reply = None,
                _ => return Err("Unsupported screenshot change.".into()),
            }
            a.composition.clear();
        }
        let next = a
            .coordinator
            .revise_context(&previous)
            .map_err(|e| e.message)?;
        // Window text read beside the screenshot keeps its lease across image review steps.
        let _ = a.window.state.rebase_for_reply(&previous, &next);
        if a.image.broker.preview(&previous, Instant::now()).is_ok() {
            a.image
                .broker
                .rebase(&previous, &next)
                .map_err(safe_error)?;
        }
        a.image.session = Some(next.clone());
        a.output.clear();
        next
    };
    rt.publish(&app);
    serde_json::to_value(rt.screenshot_view(&app, &next)?)
        .map_err(|_| "Screenshot view unavailable.".into())
}
