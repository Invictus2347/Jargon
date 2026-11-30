//! Explicit local OCR capture; native source authority survives asynchronous dispatch waits.
use super::*;
use jargon_domain::{ocr_context::*, ocr_contract::OcrHostView};
#[derive(Default)]
pub(super) struct OcrHost {
    state: OcrState,
    consent: Option<LocalOcrConsent>,
    frozen: Option<FrozenOcrText>,
    session: Option<DictationKey>,
    requested: bool,
    armed: bool,
    lease: Option<String>,
    notice: String,
}
impl OcrHost {
    pub(super) fn invalidate(&mut self) {
        self.state.clear();
        self.frozen = None;
        self.consent = None;
        self.armed = false;
        self.lease = None;
        if self.requested {
            self.notice =
                "OCR context changed or expired. Capture again explicitly, or omit it.".into();
        }
    }
    pub(super) fn clear(&mut self) {
        self.invalidate();
        self.requested = false;
        self.session = None;
        self.notice.clear();
    }
    fn requested_for(&self, key: &DictationKey) -> bool {
        self.requested
            && self
                .session
                .as_ref()
                .is_some_and(|s| s.session_id == key.session_id && s.generation == key.generation)
    }
}
fn error(e: OcrError) -> String {
    match e {
        OcrError::SourceDenied => "Jargon can\u{2019}t read this window. It never reads password fields, password managers or the lock screen.",
        OcrError::NoText => "No readable text was found in that window.",
        OcrError::SourceChanged => "The window changed while Jargon was reading it. Try again.",
        OcrError::Expired | OcrError::ConsentRequired | OcrError::IdentityChanged | OcrError::RouteChanged => "That screen reading expired. Read the window again.",
        OcrError::Cancelled => "Screen reading was cancelled.",
        _ => "Reading the screen didn\u{2019}t work this time. Try again.",
    }
    .into()
}
impl Runtime {
    fn ocr_allowed(&self, app: &tauri::AppHandle, a: &Authority) -> Result<(), String> {
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let preferences = a
            .coordinator
            .snapshot()
            .session
            .as_ref()
            .map(|key| a.session_preferences(key, &settings.preferences))
            .unwrap_or(settings.preferences);
        if preferences.mode != jargon_vault::Mode::Jargon
            || !preferences.context_enabled
            || a.mapping_options.literal
        {
            return Err("Start with the Prompt or Command key and turn on \u{201c}Let Jargon read the screen when I ask\u{201d} in Settings \u{203a} General first.".into());
        }
        if !screenshot::screen_allowed() {
            return Err("Reading the screen needs Screen Recording. Allow it in Settings \u{203a} General \u{203a} Use what\u{2019}s on screen.".into());
        }
        if !self.insertion.permission_status() {
            return Err("Reading the screen needs Accessibility so Jargon can tell which window is focused.".into());
        }
        Ok(())
    }
    pub(super) fn ocr_view(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> Result<OcrHostView, String> {
        let mut a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        if self.ocr_allowed(app, &a).is_err() {
            a.ocr.invalidate();
        }
        let consent = a.ocr.consent.clone();
        let view = a.ocr.state.view(key, consent.as_ref());
        Ok(OcrHostView {
            snapshot: a.coordinator.snapshot(),
            view,
            requested: a.ocr.requested_for(key),
            armed: a.ocr.armed,
            source_qualified: true,
            notice: a.ocr.notice.clone(),
        })
    }
    pub(crate) fn capture_ocr(&self, app: &tauri::AppHandle) -> Result<(), String> {
        let reservation = self.reserve_maintenance()?;
        let started = Instant::now();
        let (key, work, lease) = {
            let mut a = self.authority()?;
            self.ocr_allowed(app, &a)?;
            let key = a
                .coordinator
                .snapshot()
                .session
                .ok_or("Create a draft first.")?;
            a.coordinator.text(&key, false).map_err(|e| e.message)?;
            if !a.ocr.armed {
                return Err("Allow the next local OCR capture in the draft first.".into());
            }
            a.ocr.armed = false;
            let consent = a.ocr.consent.clone().ok_or("Local OCR consent expired.")?;
            // Any ordinary app's focused window; secure contexts are refused on bind.
            let admissions = [jargon_domain::image_context::SourceAdmission::ordinary_apps()];
            let work = a
                .ocr
                .state
                .begin_capture(&key, &consent, &admissions)
                .map_err(error)?;
            let lease = uuid::Uuid::new_v4().to_string();
            a.ocr.lease = Some(lease.clone());
            (key, work, lease)
        };
        self.publish_ocr(app, &key);
        // Source binding stays serialized; recognition must not block native cancel/purge.
        let worker = self.clone();
        let worker_app = app.clone();
        let worker_key = key.clone();
        let worker_lease = lease.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let result = work.run();
            if let Ok(mut a) = worker.authority() {
                if a.coordinator.is_current(&worker_key)
                    && a.ocr.lease.as_ref() == Some(&worker_lease)
                    && worker.ocr_allowed(&worker_app, &a).is_ok()
                {
                    let consent = a.ocr.consent.clone();
                    let _ = a
                        .ocr
                        .state
                        .finish_capture(result, &worker_key, consent.as_ref());
                    a.ocr.notice =
                        "Review the recognized text and omit uncertain regions before composing."
                            .into();
                }
            }
            drop(reservation);
            worker.publish(&worker_app);
            worker.publish_ocr(&worker_app, &worker_key);
        });
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep_until((started + Duration::from_secs(30)).into()).await;
            let publish_key = if let Ok(mut a) = rt.authority() {
                if a.ocr.lease.as_ref() == Some(&lease) {
                    a.ocr.invalidate();
                    a.composition.clear();
                    a.coordinator.snapshot().session
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(key) = publish_key {
                rt.publish_ocr(&handle, &key);
                rt.publish_composition(&handle);
            }
        });
        Ok(())
    }
    pub(crate) fn publish_ocr(&self, app: &tauri::AppHandle, key: &DictationKey) {
        if let Ok(view) = self.ocr_view(app, key) {
            let _ = app.emit_to("main", "ocr-status-v1", view);
        }
    }
    pub(super) fn attach_ocr(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
        request: &mut jargon_compose::ComposeRequestV1,
        cancel: &jargon_sync::CancellationToken,
    ) -> Result<(), String> {
        if !a.ocr.requested_for(key) {
            request.evidence.retain(|e| e.method != "window_ocr");
            return Ok(());
        }
        self.ocr_allowed(app, a)?;
        let consent = a
            .ocr
            .consent
            .as_ref()
            .ok_or("Local OCR approval expired. Capture again or omit OCR.")?;
        if a.ocr.frozen.is_none() {
            let c = &request.connection;
            let route = OcrTextRoute {
                profile_id: c.connection_profile_id.clone(),
                model_revision: c.model_profile_revision,
                approved_origin: c.approved_origin.clone(),
                consent_revision: request.policy.consent_revision,
            };
            a.ocr.frozen = Some(a.ocr.state.freeze(key, consent, route).map_err(error)?);
        }
        let frozen = a.ocr.frozen.as_ref().ok_or("OCR context expired.")?;
        cancel.restrict_deadline(frozen.deadline());
        let result = frozen.apply(request, Some(consent));
        if result.is_err() {
            a.ocr.invalidate();
        }
        result.map_err(error)
    }
}
#[tauri::command]
pub fn ocr_ipc(app: tauri::AppHandle, payload: String) -> Result<OcrHostView, String> {
    let command = decode_ocr_command(&payload).map_err(error)?;
    let key = match &command {
        OcrCommand::Get { session }
        | OcrCommand::Capture { session, .. }
        | OcrCommand::SelectRegions { session, .. }
        | OcrCommand::Confirm { session, .. }
        | OcrCommand::Omit { session }
        | OcrCommand::Cancel { session } => session.clone(),
    };
    let rt = app.state::<Runtime>();
    if matches!(command, OcrCommand::Get { .. }) {
        return rt.ocr_view(&app, &key);
    }
    let next = {
        let mut a = rt.authority()?;
        a.coordinator.text(&key, false).map_err(|e| e.message)?;
        let next = DictationKey {
            revision_id: key
                .revision_id
                .checked_add(1)
                .ok_or("Session revision exhausted.")?,
            ..key.clone()
        };
        match command {
            OcrCommand::Omit { .. } | OcrCommand::Cancel { .. } => a.ocr.clear(),
            OcrCommand::Capture {
                allow_local_ocr, ..
            } => {
                rt.ocr_allowed(&app, &a)?;
                if !allow_local_ocr {
                    return Err("Explicit local capture consent is required.".into());
                }
                a.image.clear();
                a.reply.clear();
                a.selection.clear();
                a.window.clear();
                a.ocr.clear();
                a.ocr.consent = Some(
                    LocalOcrConsent::explicit(next.clone(), next.revision_id, true)
                        .map_err(error)?,
                );
                a.ocr.requested = true;
                a.ocr.armed = true;
                a.ocr.notice = "Focus the intended window, then choose Read focused window with local OCR in the menu. No capture has happened yet.".into();
            }
            OcrCommand::SelectRegions {
                preview_id,
                region_ids,
                ..
            } => {
                rt.ocr_allowed(&app, &a)?;
                a.ocr
                    .state
                    .select_regions(&key, &preview_id, region_ids)
                    .map_err(error)?;
                let mut consent = a.ocr.consent.clone().ok_or("Local OCR consent expired.")?;
                a.ocr
                    .state
                    .rebase(&key, &next, &mut consent)
                    .map_err(error)?;
                a.ocr.consent = Some(consent);
            }
            OcrCommand::Confirm { preview_id, .. } => {
                rt.ocr_allowed(&app, &a)?;
                a.ocr.state.confirm(&key, &preview_id).map_err(error)?;
                let mut consent = a.ocr.consent.clone().ok_or("Local OCR consent expired.")?;
                a.ocr
                    .state
                    .rebase(&key, &next, &mut consent)
                    .map_err(error)?;
                a.ocr.consent = Some(consent);
            }
            _ => return Err("Unsupported OCR change.".into()),
        }
        let actual = a.coordinator.revise_context(&key).map_err(|e| e.message)?;
        a.ocr.session = Some(actual.clone());
        a.composition.clear();
        a.output.clear();
        actual
    };
    rt.publish(&app);
    rt.ocr_view(&app, &next)
}
