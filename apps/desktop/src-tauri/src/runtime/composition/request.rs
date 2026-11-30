//! Building a composition request from the draft, its mappings, clarification and captured context.
use super::*;

/// A screenshot request to send, its PNG and when the capture expires.
pub(super) struct ImageInput {
    pub(super) request: jargon_compose::ComposeRequestV2,
    pub(super) png: zeroize::Zeroizing<Vec<u8>>,
    pub(super) expires: Instant,
}

/// The draft's original text when the mapping baseline must be recomputed, and
/// what the current mappings make of it.
pub(super) struct Rebase {
    pub(super) original: Option<String>,
    pub(super) mapped: Option<jargon_mappings::ResolveResult>,
}

/// How a composition starts: a new request, the previous one again, or the
/// previous one with a clarification choice.
pub(super) enum Start {
    New {
        options: ComposeOptions,
        rewrite_phrase: bool,
    },
    Retry,
    Choose(String),
}

/// What a new composition request is built from.
pub(super) struct RequestInputs<'a> {
    pub(super) text: String,
    pub(super) settings: &'a crate::settings::SettingsSnapshot,
    pub(super) connection: jargon_compose::Connection,
    pub(super) rebase: &'a Rebase,
    pub(super) rewrite_phrase: bool,
}

/// One composition attempt handed to its worker. The reservation keeps
/// maintenance out until the attempt settles.
pub(super) struct Attempt {
    pub(super) key: DictationKey,
    pub(super) request: ComposeRequestV1,
    pub(super) cancel: ComposeCancel,
    pub(super) reservation: RuntimeReservation,
}

pub(super) const LITERAL_NO_COMPOSE: &str =
    "Literal preserves exactly what you dictated. Start a non-Literal session to compose.";
pub(super) const PREPARE_FAILED: &str =
    "The remote request could not be prepared. Check the selected connection and text consent.";
pub(super) const VALIDATION_FAILED: &str =
    "The provider result failed native validation. Your Original remains available.";

pub(super) fn resolve_profile(
    app: &tauri::AppHandle,
    options: Option<&ComposeOptions>,
    settings: &crate::settings::SettingsSnapshot,
) -> Result<Option<jargon_domain::style_profiles::ResolvedProfile>, String> {
    options
        .map(|options| {
            app.state::<crate::settings::SettingsState>()
                .with_vault(|vault| {
                    let book = jargon_domain::style_profiles::ProfileRepository::load(vault)?;
                    jargon_domain::style_profiles::resolve_compose_profile(
                        &book,
                        settings.preferences.mapping_domain.as_deref(),
                        &settings.preferences,
                        options,
                        settings
                            .revision
                            .try_into()
                            .map_err(|_| "Settings revision exhausted.")?,
                    )
                })
        })
        .transpose()
}

/// Builds a new request from the draft, keeping what an earlier attempt fixed.
/// A mapping rebase moves the draft to a new revision, so this returns the
/// session's key as it stands afterwards.
pub(super) fn new_request(
    a: &mut Authority,
    key: DictationKey,
    options: ComposeOptions,
    inputs: RequestInputs,
) -> Result<(DictationKey, ComposeRequestV1), String> {
    let RequestInputs {
        text,
        settings,
        connection,
        rebase,
        rewrite_phrase,
    } = inputs;
    let mappings_enabled = settings.preferences.mappings_enabled;
    let prior = a.composition.request.clone();
    let baseline = if let Some(original) = &rebase.original {
        rebase
            .mapped
            .as_ref()
            .map_or_else(|| original.clone(), |resolved| resolved.mapped_text.clone())
    } else {
        prior
            .as_ref()
            .map_or(text, |request| request.request.text.clone())
    };
    let mappings = if rebase.original.is_some() {
        rebase.mapped.as_ref()
    } else if prior.is_none() && mappings_enabled {
        a.mapping_result.as_ref()
    } else {
        None
    };
    let exact_phrase = prior.as_ref().map_or_else(
        || a.code_phrase.as_ref().is_some_and(|p| p.expanded.is_some()),
        |r| r.request.exact_code_phrase,
    );
    let rewrite_phrase = rewrite_phrase
        || prior
            .as_ref()
            .is_some_and(|r| r.request.rewrite_expanded_prompt);
    let mut request = build_request(
        &key,
        a.coordinator
            .original_revision_identity(&key)
            .map_err(|e| e.message)?
            .revision_id,
        baseline,
        &settings.preferences,
        settings.revision,
        options,
        connection,
        mappings,
        exact_phrase,
        rewrite_phrase,
    )?;
    if let Some(prior) = prior {
        request.request.original_revision_id = prior.request.original_revision_id;
        if rebase.original.is_none() {
            request.request.baseline_revision_id = prior.request.baseline_revision_id;
        }
        request.request.clarification = prior.request.clarification;
        if mappings_enabled && rebase.original.is_none() {
            request.definitions = prior.definitions;
            request.protected_spans = prior.protected_spans;
        }
    }
    if rebase.original.is_none() {
        return Ok((key, request));
    }
    a.coordinator
        .apply_mapping_baseline(&key, request.request.text.clone())
        .map_err(|e| e.message)?;
    // A successful baseline replacement advances the revision of the session it
    // validated, so the coordinator still holds that session here.
    #[expect(
        clippy::expect_used,
        reason = "apply_mapping_baseline succeeds only on a current session"
    )]
    let key = a
        .coordinator
        .snapshot()
        .session
        .expect("mapped baseline keeps the session");
    a.selection.state.invalidate_for_edit(&key);
    a.window.state.invalidate_for_edit(&key);
    a.invocation.revoke();
    a.preparation.clear();
    request.identity.revision_id = key.revision_id;
    request.request.baseline_revision_id = if mappings_enabled {
        key.revision_id
    } else {
        request.request.original_revision_id
    };
    a.output.clear();
    a.mapping_result = rebase.mapped.clone();
    a.mapping_options.use_mappings = mappings_enabled;
    a.mapping_domain = settings.preferences.mapping_domain.clone();
    Ok((key, request))
}

/// The previous request again, as a new attempt on the current connection.
pub(super) fn retried_request(
    a: &Authority,
    key: &DictationKey,
    connection: jargon_compose::Connection,
    settings_revision: u64,
) -> Result<ComposeRequestV1, String> {
    let mut previous = a
        .composition
        .request
        .clone()
        .ok_or("There is no composition to retry.")?;
    previous.identity.attempt_id = uuid::Uuid::new_v4().to_string();
    previous.identity.revision_id = key.revision_id;
    previous.connection = connection;
    if a.composition.settings_revision != settings_revision {
        return Err(
            "Composition settings changed. Start a new composition from the current draft.".into(),
        );
    }
    Ok(previous)
}

impl Runtime {
    pub(super) fn begin_composition(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        start: Start,
        loading: Option<ComposeCancel>,
    ) -> Result<CompositionView, String> {
        let (options, rewrite_phrase, choice_id) = match start {
            Start::New {
                options,
                rewrite_phrase,
            } => (Some(options), rewrite_phrase, None),
            Start::Retry => (None, false, None),
            Start::Choose(choice_id) => (None, false, Some(choice_id)),
        };
        let build_started = Instant::now();
        let reservation = self.reserve_maintenance()?;
        let mut settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        if let Ok(a) = self.authority() {
            settings.preferences = a.session_preferences(&key, &settings.preferences);
        }
        let connection = self.rewrite_connection()?;
        let consent_revision = self.rewrite_consent_revision()?;
        let remote = self.is_direct()
            || self.is_router()
            || self.is_anthropic()
            || self.is_chatgpt()
            || self.is_cli();
        let bundled = self.is_bundled();
        let (route_label, model_label) = self.rewrite_labels()?;
        let cancel = ComposeCancel::new();
        let rebase = self.mapping_rebase(app, &key, options.is_some(), &settings.preferences)?;
        let (key, request, image_input) = {
            let mut a = self.authority()?;
            if loading.as_ref().is_some_and(ComposeCancel::is_cancelled) {
                return Err("Composition cancelled.".into());
            }
            let text = a.coordinator.text(&key, false).map_err(|e| e.message)?;
            if a.mapping_options.literal {
                return Err(LITERAL_NO_COMPOSE.into());
            }
            let clarification =
                self.clarification(&a, &key, choice_id, &connection, settings.revision)?;
            let resolved_profile = resolve_profile(app, options.as_ref(), &settings)?;
            let profile_receipt = resolved_profile
                .as_ref()
                .and_then(|p| p.receipt.clone())
                .or_else(|| {
                    if options.is_none() {
                        a.composition
                            .view
                            .as_ref()
                            .and_then(|v| v.input.as_ref())
                            .and_then(|i| i.profile.clone())
                    } else {
                        None
                    }
                });
            let (key, mut request) = if let Some(options) = options {
                let inputs = RequestInputs {
                    text,
                    settings: &settings,
                    connection,
                    rebase: &rebase,
                    rewrite_phrase,
                };
                new_request(&mut a, key, options, inputs)?
            } else {
                let request = retried_request(&a, &key, connection, settings.revision)?;
                (key, request)
            };
            if let Some(profile) = resolved_profile {
                profile.apply(&mut request);
            }
            a.entry.apply_request(&key, &mut request);
            request.policy.consent_revision = consent_revision;
            if let Some(clarification) = clarification {
                request.request.clarification = Some(clarification);
            }
            self.add_current_meanings(
                app,
                &mut request,
                settings.preferences.mapping_domain.as_deref(),
            )?;
            let (feature_permit, image_input) =
                self.attach_request_context(app, &mut a, &key, &mut request, &cancel, remote)?;
            let mut input = jargon_domain::composition_contract::CompositionInput::from_request(
                &request,
                route_label,
                model_label,
                image_input.is_some(),
            );
            input.profile = profile_receipt;
            // An image reply is Copy only, except a screenshot-only Command that is
            // pasted like any other Command result.
            input.copy_only |= image_input
                .as_ref()
                .is_some_and(|image| image.request.image_reply.is_some())
                && !a.contextual.inserts(&key);
            let sequence = a
                .composition
                .view
                .as_ref()
                .map_or(0, |v| v.sequence.saturating_add(1));
            a.cleanup = None;
            a.invocation.revoke();
            a.composition.clear();
            a.composition.request = Some(request.clone());
            a.composition.feature_permit = Some(feature_permit);
            a.composition.settings_revision = settings.revision;
            a.composition.dispatch_started = false;
            a.composition.cancel = Some(cancel.clone());
            a.composition.view = Some(CompositionView {
                session: key.clone(),
                sequence,
                phase: CompositionPhase::Composing,
                review: None,
                error: None,
                remote_preview: None,
                remote_error: None,
                auto_deliver: a.composition.auto.as_ref().is_some_and(|x| x.owns(&key)),
                input: Some(input),
            });
            (key, request, image_input)
        };
        jargon_latency::record(jargon_latency::Span::RequestBuild, build_started);
        if image_input.is_some() {
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.set_request_screenshot(true);
            }
        }
        self.publish(app);
        self.publish_composition(app);
        let initial = self
            .composition_view(&key)?
            .ok_or("Composition was cancelled.")?;
        let attempt = Attempt {
            key,
            request,
            cancel,
            reservation,
        };
        if remote {
            let service = self.remote_service()?;
            self.spawn_remote_preparation(app, attempt, service, image_input);
        } else {
            self.spawn_local_generation(app, attempt, bundled, settings.revision);
        }
        Ok(initial)
    }
    /// A changed mapping toggle or domain explicitly recomputes the ASR
    /// baseline; mapped text is never left unprotected under a
    /// disabled-mappings claim. Only a new composition (`composing`) rebases.
    pub(super) fn mapping_rebase(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        composing: bool,
        preferences: &jargon_vault::Preferences,
    ) -> Result<Rebase, String> {
        let original = {
            let a = self.authority()?;
            let original = a.coordinator.text(key, true).map_err(|e| e.message)?;
            let rebase = (a.code_phrase.as_ref().is_none_or(|p| p.expanded.is_none())
                && a.mapping_domain != preferences.mapping_domain)
                || needs_mapping_rebase(
                    a.composition
                        .request
                        .as_ref()
                        .map(|r| (r.controls.mappings_enabled, r.request.exact_code_phrase)),
                    a.mapping_result.is_some(),
                    a.mapping_options.use_mappings,
                    preferences.mappings_enabled,
                );
            (composing && rebase).then_some(original)
        };
        let mapped = match &original {
            Some(original) if preferences.mappings_enabled => {
                let frozen = app
                    .state::<crate::settings::SettingsState>()
                    .with_vault(|vault| {
                        MappingRepository::load(vault)
                            .and_then(|library| {
                                library.freeze(preferences.mapping_domain.as_deref())
                            })
                            .map_err(|e| e.to_string())
                    })?;
                Some(
                    frozen
                        .resolve(original, &ResolveOptions::default())
                        .map_err(|e| e.to_string())?,
                )
            }
            _ => None,
        };
        Ok(Rebase { original, mapped })
    }
    /// The clarification the user chose from the current review, if any.
    pub(super) fn clarification(
        &self,
        a: &Authority,
        key: &DictationKey,
        choice_id: Option<String>,
        connection: &jargon_compose::Connection,
        settings_revision: u64,
    ) -> Result<Option<String>, String> {
        let Some(id) = choice_id else {
            return Ok(None);
        };
        let view = a
            .composition
            .view
            .as_ref()
            .filter(|view| &view.session == key)
            .ok_or("This choice expired.")?;
        let review = view.review.as_ref().ok_or("This choice expired.")?;
        validate_review_authority(
            review,
            connection,
            settings_revision,
            self.rewrite_consent_revision()?,
        )?;
        Ok(Some(
            review
                .choices
                .iter()
                .find(|(choice, _)| choice == &id && !choice.ends_with(":keep"))
                .ok_or("This choice is no longer available.")?
                .1
                .clone(),
        ))
    }
    /// Adds the captured context (selection, window, reply source, screen text and
    /// screenshot) to the request and admits the model feature. Returns the
    /// feature permit and the screenshot to send, if any.
    pub(super) fn attach_request_context(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
        request: &mut ComposeRequestV1,
        cancel: &ComposeCancel,
        remote: bool,
    ) -> Result<(FrozenFeaturePermit, Option<ImageInput>), String> {
        self.attach_selection(app, a, key, request, cancel)?;
        self.attach_window(app, a, key, request, cancel)?;
        self.attach_reply(app, a, key, request, cancel)?;
        let feature_permit = self.admit_model_feature(
            app,
            a,
            jargon_domain::model_capabilities::ModelFeature::TextRewrite,
            jargon_domain::model_capabilities::FeatureStage::Dispatch,
        )?;
        if request.request.exact_code_phrase && !request.request.rewrite_expanded_prompt {
            return Err("Use Rewrite expanded prompt to explicitly rewrite a code phrase.".into());
        }
        self.attach_ocr(app, a, key, request, cancel)?;
        let image_request = self.prepare_screenshot(app, a, key, request)?;
        // Only the remote routes have an image path: an image is refused, never dropped.
        if image_request.is_some() && !remote {
            a.image.invalidate();
            return Err(command_vision::VISION_REQUIRED.into());
        }
        let image_input = image_request
            .map(|r| {
                let attachment = a
                    .image
                    .attachment
                    .as_ref()
                    .ok_or("Image attachment expired.")?;
                let bytes = attachment
                    .with_encoded(|bytes| zeroize::Zeroizing::new(bytes.to_vec()))
                    .map_err(|_| "Image attachment expired.")?;
                Ok::<_, String>(ImageInput {
                    request: r,
                    png: bytes,
                    expires: attachment.deadline(),
                })
            })
            .transpose();
        match image_input {
            Ok(image_input) => Ok((feature_permit, image_input)),
            Err(error) => {
                a.image.invalidate();
                Err(error)
            }
        }
    }
}
