//! The local routes: on-device and loopback generation, and connecting or disconnecting a local server.
use super::*;

/// The saved Ollama / LM Studio / llama.cpp profile. The vault only stores
/// records under UUID ids, so this is a fixed one.
pub(in crate::runtime) const LOCAL_PROFILE: &str = "b76bb778-0c50-4b3a-b9a6-5186d30002ce";

pub(super) fn connection_view(
    rt: &Runtime,
    settings: &crate::settings::SettingsState,
) -> Result<EndpointSnapshot, String> {
    let mut snapshot = rt.local_endpoint.snapshot().map_err(|e| e.to_string())?;
    if snapshot.profile.is_none() {
        snapshot.profile = settings
            .with_vault(|vault| {
                vault
                    .get_document(DocumentKind::ConnectionProfile, LOCAL_PROFILE)
                    .map_err(|e| e.to_string())?
                    .map(|document| {
                        serde_json::from_value::<ConnectionProfile>(document.value)
                            .map_err(|_| "Saved local profile is unreadable.".to_string())
                    })
                    .transpose()
            })
            .unwrap_or(None);
    }
    Ok(snapshot)
}
/// What a change of local route invalidates.
pub(super) fn reset_for_route_change(a: &mut Authority) {
    a.invocation.revoke();
    a.composition.clear();
    a.model_failure = None;
    a.invalidate_screenshot();
    a.invalidate_reply();
    a.selection.clear();
    a.window.clear();
    a.preparation.clear();
}

/// Connects the local endpoint and makes it the selected rewriter. The profile
/// is saved only if that connection is still the current one.
pub(super) async fn connect_local(
    app: &tauri::AppHandle,
    profile: ConnectionProfile,
) -> Result<EndpointSnapshot, String> {
    let rt = app.state::<Runtime>();
    let settings = app.state::<crate::settings::SettingsState>();
    let reservation = rt.reserve_maintenance()?;
    {
        let mut a = rt.authority()?;
        reset_for_route_change(&mut a);
    }
    let connected = rt
        .local_endpoint
        .connect(profile.clone(), ComposeCancel::new())
        .await
        .map_err(|e| e.to_string())?;
    let persistence = rt.commit_maintenance(reservation.generation(), || {
        let current = rt.local_endpoint.snapshot().map_err(|e| e.to_string())?;
        if current.generation != connected.generation || current.profile != connected.profile {
            return Err("This connection was cancelled or replaced.".into());
        }
        rt.release_bundled()?;
        settings.with_vault(|vault| {
            let old = vault
                .get_document(DocumentKind::ConnectionProfile, LOCAL_PROFILE)
                .map_err(|e| e.to_string())?;
            vault
                .apply_documents(&[DocumentChange::Put {
                    kind: DocumentKind::ConnectionProfile,
                    id: LOCAL_PROFILE.into(),
                    expected_revision: old.map(|d| d.revision),
                    schema_version: 1,
                    value: serde_json::to_value(profile).map_err(|_| "Could not store profile.")?,
                }])
                .map_err(|e| e.to_string())
        })?;
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.set_jargon_available(true);
        }
        rt.deactivate_direct(&settings)?;
        rt.deactivate_router(&settings)?;
        rt.rewrite_route
            .store(0, std::sync::atomic::Ordering::Release);
        let _ = app.emit_to("main", "local-connection-v1", &connected);
        Ok(())
    });
    if let Err(error) = persistence {
        let _ = rt.local_endpoint.disconnect();
        return Err(error);
    }
    rt.publish_bundled(app);
    // Route selected: have the server load the model now, not on the first rewrite.
    rt.warm_local();
    Ok(connected)
}

pub(super) fn disconnect_local(app: &tauri::AppHandle) -> Result<EndpointSnapshot, String> {
    let rt = app.state::<Runtime>();
    super::diagnostics::cancel_preview(app);
    let snapshot = {
        let mut a = rt.authority()?;
        reset_for_route_change(&mut a);
        let snapshot = rt.local_endpoint.disconnect().map_err(|e| e.to_string())?;
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.set_jargon_available(false);
        }
        let _ = app.emit_to("main", "local-connection-v1", &snapshot);
        snapshot
    };
    rt.publish(app);
    rt.publish_bundled(app);
    Ok(snapshot)
}

impl Runtime {
    /// Generates on the bundled model or the local endpoint, on the async runtime.
    /// The hotkey rewrite settles once the reservation is released.
    pub(super) fn spawn_local_generation(
        &self,
        app: &tauri::AppHandle,
        attempt: Attempt,
        bundled: bool,
        settings_revision: u64,
    ) {
        let rt = self.clone();
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            let Attempt {
                key,
                request,
                cancel,
                reservation,
            } = attempt;
            let attempt = request.identity.attempt_id.clone();
            let generation_started = Instant::now();
            let result = rt
                .generate_locally(&handle, &key, request, &cancel, bundled, settings_revision)
                .await;
            if let Ok(mut a) = rt.authority() {
                let current = accepts_completion(
                    a.coordinator.snapshot().session.as_ref(),
                    &key,
                    a.composition.request.as_ref().map(|r| &r.identity),
                    &attempt,
                    cancel.is_cancelled(),
                ) && handle
                    .state::<crate::settings::SettingsState>()
                    .snapshot()
                    .is_ok_and(|s| s.revision == settings_revision);
                if current {
                    super::diagnostics::record(
                        &handle,
                        jargon_domain::diagnostics::DiagnosticStage::LocalGeneration,
                        if result.is_ok() {
                            jargon_domain::diagnostics::DiagnosticOutcome::Succeeded
                        } else {
                            jargon_domain::diagnostics::DiagnosticOutcome::Failed
                        },
                        super::diagnostics::elapsed(generation_started),
                    );
                    if let Some(view) = a.composition.view.as_mut() {
                        view.sequence = view.sequence.saturating_add(1);
                        match result {
                            Ok(review) => {
                                view.review = Some(review);
                                view.phase = CompositionPhase::Review;
                            }
                            Err(error) => {
                                view.error = Some(error);
                                view.phase = CompositionPhase::Failed;
                            }
                        }
                    }
                    a.ocr.invalidate();
                    a.composition.cancel = None;
                }
            }
            rt.publish_composition(&handle);
            drop(reservation);
            rt.settle_rewrite(&handle, Settle::Completed);
        });
    }
    pub(super) async fn generate_locally(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        request: ComposeRequestV1,
        cancel: &ComposeCancel,
        bundled: bool,
        settings_revision: u64,
    ) -> Result<ReviewData, String> {
        let identity = request.identity.clone();
        let policy = request.policy.clone();
        self.validate_composition_feature(app, key)?;
        let prepared = if bundled {
            self.bundled
                .prepare(request, &identity, &policy, cancel.clone())
                .await
                .map_err(|e| e.to_string())?
        } else {
            self.local_endpoint
                .prepare(request, &identity, &policy, cancel.clone())
                .await
                .map_err(|e| e.to_string())?
        };
        let LocalPreparation::Prepared(prepared) = prepared else {
            return Err("This operation preserves the current text without a model call.".into());
        };
        self.validate_composition_feature(app, key)?;
        let response = if bundled {
            self.bundled
                .dispatch(*prepared)
                .await
                .map_err(|e| e.to_string())?
        } else {
            self.local_endpoint
                .dispatch(*prepared)
                .await
                .map_err(|e| e.to_string())?
        };
        response
            .validate(&identity, &policy, &NoCapabilities)
            .map(|v| {
                let mut review = ReviewData::from(v);
                review.settings_revision = settings_revision;
                review
            })
            .map_err(|e| e.to_string())
    }
}
