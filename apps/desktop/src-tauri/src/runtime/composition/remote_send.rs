//! Remote routes: preparing a request, parking it for Send, dispatching it and recording the result.
use super::*;

/// Parks a prepared remote request for Send, or records why it failed.
pub(super) fn accept_remote_preparation(
    a: &mut Authority,
    request: &ComposeRequestV1,
    authority: Result<(), String>,
    result: jargon_direct_api::Result<Option<super::remote::PreparedRemote>>,
) {
    match (authority, result) {
        (Ok(()), Ok(Some(prepared))) => {
            let preview = prepared.preview();
            a.composition.pending_remote =
                Some(jargon_domain::composition_guards::PendingSend::new(
                    preview.preview_id.clone(),
                    prepared,
                ));
            if let Some(view) = &mut a.composition.view {
                view.phase = CompositionPhase::AwaitingSend;
                view.remote_preview = Some(preview.into());
                view.sequence = view.sequence.saturating_add(1);
            }
        }
        (authority, result) => {
            if let Some(view) = &mut a.composition.view {
                view.phase = CompositionPhase::Failed;
                view.error = Some(authority.err().unwrap_or_else(|| PREPARE_FAILED.into()));
                view.remote_error = result.err().map(Into::into);
                view.sequence = view.sequence.saturating_add(1);
            }
            a.ocr.invalidate();
            a.composition.cancel = None;
            if request.identity.schema_version == 2 {
                a.image.invalidate();
            }
        }
    }
}

/// What a parked remote request was prepared under, kept while it is sent and
/// its result recorded.
pub(super) struct SendContext {
    pub(super) request: ComposeRequestV1,
    pub(super) cancel: ComposeCancel,
    pub(super) service: super::remote::RemoteService,
    pub(super) settings_revision: u64,
}

impl Runtime {
    /// Publishes the composition and every API connection after a remote
    /// preparation or dispatch, which can change both.
    pub(super) fn publish_remote_state(&self, app: &tauri::AppHandle) {
        self.publish_composition(app);
        self.publish_api_connections(app);
    }
    /// Prepares the request on a remote route and parks it for Send, on the async
    /// runtime. The hotkey rewrite settles once the reservation is released.
    pub(super) fn spawn_remote_preparation(
        &self,
        app: &tauri::AppHandle,
        attempt: Attempt,
        service: super::remote::RemoteService,
        image_input: Option<ImageInput>,
    ) {
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let preparing = Instant::now();
            let cancel = attempt.cancel.clone();
            let result = if let Some(image) = image_input {
                service
                    .prepare_image(image.request, image.png, cancel, image.expires)
                    .await
            } else {
                service.prepare(&attempt.request, cancel).await
            };
            jargon_latency::record(jargon_latency::Span::RequestPrepare, preparing);
            rt.finish_remote_preparation(&handle, &attempt, &service, result);
            // The reservation is released: an auto-send or delivery may proceed.
            drop(attempt);
            rt.settle_rewrite(&handle, Settle::Completed);
        });
    }
    /// Records a prepared remote request for the attempt that is still current.
    /// A superseded attempt publishes nothing.
    pub(super) fn finish_remote_preparation(
        &self,
        app: &tauri::AppHandle,
        attempt: &Attempt,
        service: &super::remote::RemoteService,
        result: jargon_direct_api::Result<Option<super::remote::PreparedRemote>>,
    ) {
        if let Ok(mut a) = self.authority() {
            if !accepts_completion(
                a.coordinator.snapshot().session.as_ref(),
                &attempt.key,
                a.composition.request.as_ref().map(|r| &r.identity),
                &attempt.request.identity.attempt_id,
                attempt.cancel.is_cancelled(),
            ) {
                return;
            }
            let authority = self.prepared_remote_authority(
                app,
                &mut a,
                &attempt.key,
                service,
                &attempt.request,
            );
            accept_remote_preparation(&mut a, &attempt.request, authority, result);
        }
        self.publish_remote_state(app);
    }
    /// Whether a request prepared on `service` may still be offered for Send:
    /// the same route, model feature, screenshot, settings and consent.
    pub(super) fn prepared_remote_authority(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
        service: &super::remote::RemoteService,
        request: &ComposeRequestV1,
    ) -> Result<(), String> {
        if !service.current(self) {
            return Err("The selected route changed.".to_string());
        }
        self.validate_model_feature(
            app,
            a,
            a.composition
                .feature_permit
                .as_ref()
                .ok_or("Model capability approval expired.")?,
        )?;
        self.validate_screenshot(app, a, key)?;
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        jargon_domain::composition_guards::validate_attempt_authority(
            request,
            &service.connection().map_err(|e| e.to_string())?,
            a.composition.settings_revision,
            settings.revision,
            self.rewrite_consent_revision()?,
        )
    }
    pub(super) fn send_remote(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        preview_id: String,
    ) -> Result<CompositionView, String> {
        let reservation = self.reserve_maintenance()?;
        let (prepared, send) = self.take_pending_send(app, &key, &preview_id)?;
        let initial = self
            .composition_view(&key)?
            .ok_or("Composition cancelled.")?;
        self.publish_composition(app);
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let started = Instant::now();
            let result = send
                .service
                .dispatch(prepared, &preview_id, || {
                    let Ok(mut a) = rt.authority() else {
                        return false;
                    };
                    if !accepts_completion(
                        a.coordinator.snapshot().session.as_ref(),
                        &key,
                        a.composition.request.as_ref().map(|r| &r.identity),
                        &send.request.identity.attempt_id,
                        send.cancel.is_cancelled(),
                    ) {
                        return false;
                    }
                    rt.revalidate_context(&handle, &mut a, &key).is_ok()
                })
                .await;
            jargon_latency::record(jargon_latency::Span::LlmDispatch, started);
            rt.finish_remote_dispatch(&handle, &key, &send, started, result);
            drop(reservation);
            rt.settle_rewrite(&handle, Settle::Completed);
        });
        Ok(initial)
    }
    /// Takes the parked request for `preview_id` once its route, settings,
    /// consent, model feature and context are confirmed unchanged.
    pub(super) fn take_pending_send(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        preview_id: &str,
    ) -> Result<(super::remote::PreparedRemote, SendContext), String> {
        let mut a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        if !self.is_direct()
            && !self.is_router()
            && !self.is_anthropic()
            && !self.is_chatgpt()
            && !self.is_cli()
        {
            return Err("The selected connection changed. Prepare a new request.".into());
        }
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let service = self.remote_service()?;
        let connection = service.connection().map_err(|e| e.to_string())?;
        let consent = self.rewrite_consent_revision()?;
        let request = a
            .composition
            .request
            .clone()
            .ok_or("This preview expired.")?;
        jargon_domain::composition_guards::validate_attempt_authority(
            &request,
            &connection,
            a.composition.settings_revision,
            settings.revision,
            consent,
        )?;
        let view = a
            .composition
            .view
            .as_ref()
            .filter(|v| &v.session == key && matches!(v.phase, CompositionPhase::AwaitingSend))
            .ok_or("There is no pending send for this session.")?;
        if view.remote_preview.as_ref().map(|p| p.preview_id.as_str()) != Some(preview_id) {
            return Err("This preview was replaced. Review the current request.".into());
        }
        let cancel = a
            .composition
            .cancel
            .clone()
            .ok_or("This request was cancelled.")?;
        if cancel.is_cancelled() {
            return Err("This request was cancelled.".into());
        }
        let feature_permit = a
            .composition
            .feature_permit
            .as_ref()
            .ok_or("Model capability approval expired.")?;
        self.validate_model_feature(app, &a, feature_permit)?;
        self.revalidate_context(app, &mut a, key)?;
        let prepared = a
            .composition
            .pending_remote
            .as_mut()
            .ok_or("This request was already sent or cancelled.")?
            .take(preview_id)?;
        a.composition.pending_remote = None;
        a.composition.dispatch_started = true;
        if let Some(view) = &mut a.composition.view {
            view.phase = CompositionPhase::Composing;
            view.sequence = view.sequence.saturating_add(1);
            view.remote_preview = None;
            view.remote_error = None;
            view.error = None;
        }
        Ok((
            prepared,
            SendContext {
                request,
                cancel,
                service,
                settings_revision: settings.revision,
            },
        ))
    }
    /// Records a remote dispatch's result for the attempt that is still current.
    pub(super) fn finish_remote_dispatch(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        sent: &SendContext,
        started: Instant,
        result: jargon_direct_api::Result<super::remote::RemoteResponse>,
    ) {
        if let Ok(mut a) = self.authority() {
            // A known provider failure belongs to the connection, even if the
            // draft was edited after dispatch. Never republish the stale draft.
            if sent.service.current(self) {
                if let (Err(error), Ok(current_connection)) = (&result, sent.service.connection()) {
                    if let Some(fault) =
                        super::model_availability::ModelOperationalFault::from_error(
                            &sent.request.connection,
                            error,
                        )
                    {
                        if fault.matches(&current_connection) {
                            a.model_failure = Some(fault);
                        }
                    }
                }
            }
            let current = accepts_completion(
                a.coordinator.snapshot().session.as_ref(),
                key,
                a.composition.request.as_ref().map(|r| &r.identity),
                &sent.request.identity.attempt_id,
                sent.cancel.is_cancelled(),
            );
            if current {
                super::diagnostics::record(
                    app,
                    jargon_domain::diagnostics::DiagnosticStage::RemoteGeneration,
                    result
                        .as_ref()
                        .map_or_else(super::diagnostics::remote_outcome, |_| {
                            jargon_domain::diagnostics::DiagnosticOutcome::Succeeded
                        }),
                    started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
                );
                let outcome = self.dispatch_outcome(app, sent, result);
                if let Some(view) = &mut a.composition.view {
                    view.sequence = view.sequence.saturating_add(1);
                    match outcome {
                        Ok(review) => {
                            view.review = Some(review);
                            view.phase = CompositionPhase::Review;
                        }
                        Err((message, error)) => {
                            view.review = None;
                            view.error = Some(message);
                            view.remote_error = error;
                            view.phase = CompositionPhase::Failed;
                        }
                    }
                }
                a.ocr.invalidate();
                a.composition.cancel = None;
                if sent.request.identity.schema_version == 2 {
                    a.image.invalidate();
                }
            }
        }
        self.publish_remote_state(app);
    }
    /// The reviewed result of a remote dispatch, or the review's error line and
    /// the provider's error.
    pub(super) fn dispatch_outcome(
        &self,
        app: &tauri::AppHandle,
        sent: &SendContext,
        result: jargon_direct_api::Result<super::remote::RemoteResponse>,
    ) -> Result<
        ReviewData,
        (
            String,
            Option<jargon_domain::composition_contract::RemoteFailure>,
        ),
    > {
        let authority = (|| {
            if !sent.service.current(self) {
                return Err("The selected route changed.".to_string());
            }
            let current_settings = app.state::<crate::settings::SettingsState>().snapshot()?;
            let connection = sent.service.connection().map_err(|e| e.to_string())?;
            jargon_domain::composition_guards::validate_attempt_authority(
                &sent.request,
                &connection,
                sent.settings_revision,
                current_settings.revision,
                self.rewrite_consent_revision()?,
            )
        })();
        match (authority, result) {
            (Err(error), _) => Err((error, None)),
            (Ok(()), Err(error)) => Err((
                provider_failure_message(sent.service.failure_detail()),
                Some(error.into()),
            )),
            (Ok(()), Ok(response)) => response
                .validate(
                    &sent.request.identity,
                    &sent.request.policy,
                    &NoCapabilities,
                )
                .map(|v| {
                    let mut review = ReviewData::from(v);
                    review.settings_revision = sent.settings_revision;
                    review
                })
                .map_err(|error| (VALIDATION_FAILED.into(), Some(error.into()))),
        }
    }
}
