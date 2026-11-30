//! Native model facts and effect admission; renderer status is observational only.
use super::*;
use jargon_domain::model_capabilities::*;

#[derive(Default)]
pub(super) struct PermissionObservation {
    last: Option<(bool, bool, bool)>,
    revision: u32,
}
impl PermissionObservation {
    fn observe(
        &mut self,
        microphone: bool,
        accessibility: bool,
        screen: bool,
    ) -> Result<u32, String> {
        let current = (microphone, accessibility, screen);
        if self.last != Some(current) {
            self.revision = self
                .revision
                .checked_add(1)
                .ok_or("Permission revision exhausted.")?;
            self.last = Some(current);
        }
        Ok(self.revision)
    }
}
pub(super) struct ModelOperationalFault {
    connection: jargon_compose::Connection,
    code: String,
}
impl ModelOperationalFault {
    pub(super) fn from_error(
        connection: &jargon_compose::Connection,
        error: &jargon_direct_api::Error,
    ) -> Option<Self> {
        let code = match error.code {
            jargon_direct_api::ErrorCode::Authentication => "authentication",
            jargon_direct_api::ErrorCode::QuotaExhausted => "quota_exhausted",
            jargon_direct_api::ErrorCode::UnavailableModel => "unavailable_model",
            jargon_direct_api::ErrorCode::ProviderUnavailable => "provider_unavailable",
            _ => return None,
        };
        Some(Self {
            connection: connection.clone(),
            code: code.into(),
        })
    }
    pub(super) fn matches(&self, current: &jargon_compose::Connection) -> bool {
        self.connection.connection_profile_id == current.connection_profile_id
            && self.connection.model_profile_revision == current.model_profile_revision
            && self.connection.approved_origin == current.approved_origin
            && self.connection.route_consent_reference == current.route_consent_reference
            && self.connection.credential_reference == current.credential_reference
    }
}
fn microphone_allowed() -> bool {
    #[cfg(target_os = "macos")]
    {
        jargon_domain::native::microphone_access()
            == jargon_domain::native::MicrophoneAccess::Authorized
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}
impl Runtime {
    /// Whether the selected rewriter reads images, from real model metadata only: the adapter's
    /// pinned documented model (OpenAI API, OpenRouter), or the provider's own model list for
    /// the selected model (Anthropic, ChatGPT). Local models and command-line tools have no
    /// image path. Unknown is not vision-capable.
    pub(crate) fn vision_support(&self) -> command_vision::Vision {
        use command_vision::{vision_of, VisionSource};
        vision_of(if self.is_direct() {
            VisionSource::Pinned(
                self.direct_service()
                    .ok()
                    .and_then(|s| s.snapshot().ok())
                    .is_some_and(|s| {
                        s.model == jargon_direct_api::MODEL && s.origin == jargon_direct_api::ORIGIN
                    }),
            )
        } else if self.is_router() {
            VisionSource::Pinned(
                self.router_service()
                    .ok()
                    .and_then(|s| s.snapshot().ok())
                    .is_some_and(|s| {
                        s.connection.model == jargon_direct_api::OPENROUTER_MODEL
                            && s.connection.origin == jargon_direct_api::OPENROUTER_ORIGIN
                    }),
            )
        } else if self.is_anthropic() {
            VisionSource::Listed(self.anthropic_service().ok().and_then(|s| s.image_input()))
        } else if self.is_chatgpt() {
            VisionSource::Listed(self.chatgpt.selected_image_input())
        } else {
            VisionSource::TextOnly
        })
    }
    /// Caller holds lifecycle authority across fact collection and effect admission.
    pub(super) fn model_facts(
        &self,
        app: &tauri::AppHandle,
        a: &Authority,
        experimental: bool,
    ) -> Result<(Option<ModelCapabilityProfile>, AvailabilityFacts), String> {
        let settings = app.state::<crate::settings::SettingsState>();
        let prefs = settings.snapshot()?;
        let speech = self.speech.status().map_err(|e| e.to_string())?;
        let connection = self.rewrite_connection().ok();
        let remote = self.is_direct()
            || self.is_router()
            || self.is_anthropic()
            || self.is_chatgpt()
            || self.is_cli();
        let anthropic_text_consent = self.anthropic_consent(jargon_direct_api::DataClass::Request);
        let anthropic_image_consent = self.anthropic_consent(jargon_direct_api::DataClass::Image);
        let remote_snapshot = self.remote_snapshot();
        let route = self.route_name();
        let microphone = microphone_allowed();
        let accessibility = self.insertion.permission_status();
        let permission_revision = self
            .model_permissions
            .lock()
            .map_err(|_| "Permission state unavailable.")?
            .observe(microphone, accessibility, screenshot::screen_allowed())?;
        let mut facts = AvailabilityFacts {
            session_generation: a.coordinator.snapshot().generation,
            connection: if let Some(s) = &remote_snapshot {
                if !s.credential_stored || s.credential_deletion_pending {
                    ConnectionState::Disconnected
                } else if s.provider_response_observed {
                    ConnectionState::Connected
                } else {
                    ConnectionState::Configured
                }
            } else if connection.is_some() {
                ConnectionState::Connected
            } else {
                ConnectionState::Disconnected
            },
            authentication: if (self.is_router() && self.router_uses_browser_key())
                || self.is_chatgpt()
                || self.is_cli()
            {
                AuthenticationMethod::OAuth
            } else if remote {
                AuthenticationMethod::ApiKey
            } else {
                AuthenticationMethod::Local
            },
            quota: if remote {
                QuotaState::Unknown
            } else {
                QuotaState::NotApplicable
            },
            speech_installed: speech
                .selected_model_id
                .as_ref()
                .is_some_and(|id| speech.models.iter().any(|m| &m.id == id && m.verified)),
            microphone_allowed: microphone,
            route_allowed: true,
            policy_revision: prefs
                .revision
                .try_into()
                .map_err(|_| "Settings revision exhausted.")?,
            permission_revision,
            consent_revision: self.rewrite_consent_revision().unwrap_or(0),
            accessibility_allowed: accessibility,
            screen_recording_allowed: screenshot::screen_allowed(),
            // Functional by default: every ordinary app is in scope.
            // Secure fields and the secure_sources deny list are refused at capture.
            source_scope_allowed: true,
            text_consent: if self.is_anthropic() {
                anthropic_text_consent
            } else if let Some(s) = &remote_snapshot {
                s.consent
                    .as_ref()
                    .is_some_and(|g| g.classes.contains(&jargon_direct_api::DataClass::Request))
            } else {
                connection.is_some()
            },
            // The provider's standing screenshot-sharing choice: the API providers' "Screenshots"
            // class, or for a ChatGPT sign-in the approval of this exact route in the Command
            // screen settings, given while its model read images. A Screenshot-source image
            // still needs its own approval in the draft; a Command's window screenshot is
            // covered by this standing choice.
            image_consent: if self.is_chatgpt() {
                self.context_connection(app).ok().is_some_and(|c| {
                    contextual::approval_covers_images(
                        &c,
                        self.accepts_images(),
                        prefs.preferences.context_share_route.as_deref(),
                    )
                })
            } else if self.is_anthropic() {
                anthropic_image_consent
            } else {
                remote_snapshot.as_ref().is_some_and(|s| {
                    s.consent
                        .as_ref()
                        .is_some_and(|g| g.classes.contains(&jargon_direct_api::DataClass::Image))
                })
            },
            preview_confirmed: false,
            local_preview_requested: false,
            experimental_text_requested: experimental,
            synthetic_probe_authorized: false,
        };
        if remote {
            apply_operational_fault(a, connection.as_ref(), &mut facts);
        }
        let raw = self.raw_profile(connection.as_ref(), remote_snapshot.as_ref(), route)?;
        let vision = self.vision_support();
        let profile = raw
            .map(|mut profile| {
                self.declare_images(&mut profile, route, vision);
                // The stored catalog is read-only: its evidence carries over to an
                // unchanged profile, and nothing here writes it.
                let catalog =
                    settings.with_vault(|vault| ModelCapabilityRepository::load(vault))?;
                if let Some(old) = catalog.profiles.iter().find(|old| old.id == profile.id) {
                    profile.text_probe = old.text_probe.clone();
                    profile.image_probe = old.image_probe.clone();
                    profile.text_quality = old.text_quality.clone();
                    profile.image_quality = old.image_quality.clone();
                }
                catalog.resolve(profile)
            })
            .transpose()?;
        Ok((profile, facts))
    }
    fn anthropic_consent(&self, class: jargon_direct_api::DataClass) -> bool {
        self.is_anthropic()
            && self
                .anthropic_service()
                .ok()
                .and_then(|s| s.snapshot().ok())
                .and_then(|s| s.consent)
                .is_some_and(|g| g.classes.contains(&class))
    }
    fn remote_snapshot(
        &self,
    ) -> Option<jargon_direct_api::Snapshot<Option<jargon_direct_api::RouteDisclosure>>> {
        if self.is_router() {
            self.router_service()
                .ok()
                .and_then(|s| s.snapshot().ok())
                .map(|s| s.connection)
        } else if self.is_direct() {
            self.direct_service().ok().and_then(|s| s.snapshot().ok())
        } else if self.is_anthropic() {
            self.anthropic_service()
                .ok()
                .and_then(|s| s.snapshot().ok())
                .map(|s| jargon_direct_api::Snapshot {
                    profile_id: s.profile_id,
                    origin: s.origin,
                    model: s.model,
                    credential_stored: s.credential_stored,
                    credential_deletion_pending: s.credential_deletion_pending,
                    consent_revision: s.consent_revision,
                    consent: None,
                    in_flight: s.in_flight,
                    provider_response_observed: s.provider_response_observed,
                    route_disclosure: None,
                })
        } else {
            None
        }
    }
    fn route_name(&self) -> &'static str {
        if self.is_router() {
            "openrouter"
        } else if self.is_direct() {
            "direct-api"
        } else if self.is_anthropic() {
            "anthropic-api"
        } else if self.is_chatgpt() {
            "chatgpt-plan"
        } else if self.is_cli() {
            "local-cli"
        } else if self.is_bundled() {
            "bundled"
        } else {
            "loopback"
        }
    }
    fn raw_profile(
        &self,
        connection: Option<&jargon_compose::Connection>,
        remote_snapshot: Option<
            &jargon_direct_api::Snapshot<Option<jargon_direct_api::RouteDisclosure>>,
        >,
        route: &str,
    ) -> Result<Option<ModelCapabilityProfile>, String> {
        Ok(if let Some(c) = connection {
            let (_, model) = self.rewrite_labels()?;
            Some(ModelCapabilityProfile::text_adapter(
                format!("native-{route}"),
                ModelBinding {
                    connection_id: c.connection_profile_id.clone(),
                    origin: c.approved_origin.clone(),
                    model_id: model,
                    model_revision: if self.is_bundled() {
                        self.bundled
                            .snapshot()
                            .ok()
                            .and_then(|s| s.selected_model_id)
                            .and_then(|id| {
                                self.bundled
                                    .catalog()
                                    .iter()
                                    .find(|m| m.id == id)
                                    .map(|m| m.source_revision.to_string())
                            })
                    } else {
                        None
                    },
                    route_revision: format!(
                        "{}:{}:{}",
                        c.model_profile_revision, c.route_consent_reference, c.tokenizer_revision
                    ),
                    adapter_revision: format!("{route}-compose-v1"),
                },
                CapabilityKnowledge::Unknown,
                c.context_tokens,
                c.output_tokens,
            ))
        } else {
            remote_snapshot.map(|s| {
                ModelCapabilityProfile::text_adapter(
                    format!("native-{route}"),
                    ModelBinding {
                        connection_id: s.profile_id.clone(),
                        origin: s.origin.clone(),
                        model_id: s.model.clone(),
                        model_revision: None,
                        route_revision: format!("{route}-consent-{}", s.consent_revision),
                        adapter_revision: format!("{route}-compose-v1"),
                    },
                    CapabilityKnowledge::Unknown,
                    jargon_direct_api::CONTEXT_TOKENS,
                    jargon_direct_api::OUTPUT_TOKENS,
                )
            })
        })
    }
    /// Image input declared from pinned adapter or provider-listing facts, never from a probe.
    fn declare_images(
        &self,
        profile: &mut ModelCapabilityProfile,
        route: &str,
        vision: command_vision::Vision,
    ) {
        if (self.is_direct()
            && profile.binding.model_id == jargon_direct_api::MODEL
            && profile.binding.origin == jargon_direct_api::ORIGIN)
            || (self.is_router()
                && profile.binding.model_id == jargon_direct_api::OPENROUTER_MODEL
                && profile.binding.origin == jargon_direct_api::OPENROUTER_ORIGIN)
        {
            profile.declared_images = CapabilityKnowledge::Supported;
            profile.adapter_images = true;
            profile.binding.adapter_revision = format!("{route}-compose-v2-image-v1");
            profile.output_protocol_revision = "compose-v2-validated".into();
            profile.image_limits = Some(ImageCapabilityLimits {
                mime_types: vec!["image/png".into()],
                max_images: 1,
                max_bytes: jargon_direct_api::MAX_IMAGE_BYTES as u32,
                max_edge: 2048,
                max_pixels: 2_000_000,
                max_wire_bytes: jargon_direct_api::MAX_IMAGE_WIRE_BYTES as u32,
                estimator_revision: jargon_direct_api::IMAGE_ESTIMATOR_REVISION.into(),
                preprocessing_revision: jargon_direct_api::IMAGE_PREPROCESSING_REVISION.into(),
            });
            profile.documentation_url =
                Some("https://developers.openai.com/api/docs/guides/images-vision".into());
            // The model page lists text and image input for gpt-6-luna.
            // The images guide has no gpt-6-luna row; the nearest luna row
            // (gpt-5.6-luna) is 32px patches at 1.2x, below the 1.62x used by
            // `image_token_upper_bound`, so the admission bound stays conservative.
            // Declared from documentation only: no image probe has run.
            profile.documentation_checked_at = Some("2026-10-20".into());
        } else if (self.is_anthropic() || self.is_chatgpt()) && vision.capable() {
            // The provider's own listing says the selected model takes image input
            // (Anthropic Models API `capabilities.image_input`, ChatGPT catalog
            // `input_modalities`), or it is the Anthropic default whose image input
            // is documented. No image probe has run.
            let (estimator, preprocessing, max_bytes, max_wire, doc) = if self.is_anthropic() {
                (
                    "anthropic-image-w-h-div750-20261021-v1",
                    jargon_direct_api::IMAGE_PREPROCESSING_REVISION,
                    jargon_direct_api::MAX_IMAGE_BYTES,
                    jargon_direct_api::MAX_IMAGE_WIRE_BYTES,
                    "https://platform.claude.com/docs/en/build-with-claude/vision",
                )
            } else {
                (
                    jargon_direct_api::IMAGE_ESTIMATOR_REVISION,
                    jargon_direct_api::IMAGE_PREPROCESSING_REVISION,
                    jargon_direct_api::MAX_IMAGE_BYTES,
                    jargon_direct_api::MAX_IMAGE_WIRE_BYTES,
                    "https://developers.openai.com/api/docs/guides/images-vision",
                )
            };
            profile.declared_images = CapabilityKnowledge::Supported;
            profile.adapter_images = true;
            profile.binding.adapter_revision = format!("{route}-compose-v2-image-v1");
            profile.output_protocol_revision = "compose-v2-validated".into();
            profile.image_limits = Some(ImageCapabilityLimits {
                mime_types: vec!["image/png".into()],
                max_images: 1,
                max_bytes: max_bytes as u32,
                max_edge: 2048,
                max_pixels: 2_000_000,
                max_wire_bytes: max_wire as u32,
                estimator_revision: estimator.into(),
                preprocessing_revision: preprocessing.into(),
            });
            profile.documentation_url = Some(doc.into());
            profile.documentation_checked_at = Some("2026-10-21".into());
        }
    }
    pub(super) fn admit_model_feature(
        &self,
        app: &tauri::AppHandle,
        a: &Authority,
        feature: ModelFeature,
        stage: FeatureStage,
    ) -> Result<FrozenFeaturePermit, String> {
        let (profile, facts) = self.model_facts(app, a, true)?;
        FrozenFeaturePermit::admit(feature, stage, profile.as_ref(), &facts)
            .map_err(|d| d.repair_actions.join(" "))
    }
    pub(super) fn validate_model_feature(
        &self,
        app: &tauri::AppHandle,
        a: &Authority,
        permit: &FrozenFeaturePermit,
    ) -> Result<(), String> {
        let (profile, facts) = self.model_facts(app, a, true)?;
        permit
            .run(profile.as_ref(), &facts, || ())
            .map_err(|d| d.repair_actions.join(" "))
    }
}
/// A blocking provider error seen on this exact route and credential overrides what the
/// connection otherwise reports.
fn apply_operational_fault(
    a: &Authority,
    connection: Option<&jargon_compose::Connection>,
    facts: &mut AvailabilityFacts,
) {
    if let Some(error) = a
        .model_failure
        .as_ref()
        .filter(|fault| connection.is_some_and(|c| fault.matches(c)))
    {
        match error.code.as_str() {
            "authentication" => facts.connection = ConnectionState::Expired,
            "quota_exhausted" => facts.quota = QuotaState::Exhausted,
            "unavailable_model" | "provider_unavailable" => {
                facts.connection = ConnectionState::Unavailable
            }
            _ => {}
        }
    }
}
/// Screen text is only "available" once the user has agreed to send it to this rewriter.
pub(super) fn require_context_sharing(
    availability: &mut FeatureAvailability,
    sharing: Option<contextual::TextSharing>,
) {
    let remedy = match sharing {
        Some(contextual::TextSharing::Ask) => "Allow sharing screen text with this rewriter in Settings \u{203a} General \u{203a} Use what\u{2019}s on screen.",
        Some(contextual::TextSharing::Provider) => "Turn on \u{201c}Selected text and screen text\u{201d} for this provider in Providers.",
        _ => return,
    };
    availability.state = FeatureState::Unavailable;
    availability.dispatch_allowed = false;
    if !availability.repair_actions.iter().any(|a| a == remedy) {
        availability.repair_actions.push(remedy.into());
    }
}
#[tauri::command]
pub async fn model_availability_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<ModelAvailabilitySnapshot, String> {
    let _: ModelAvailabilityCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        1024,
        "Unsupported availability command.",
        "Unsupported availability command.",
    )?;
    let rt = app.state::<Runtime>().inner().clone();
    let generation = rt.snapshot()?.generation;
    tauri::async_runtime::spawn_blocking(move || {
        let a = rt.authority()?;
        a.coordinator.commit_if_generation(generation, || {
            let (profile, facts) = rt.model_facts(&app, &a, true)?;
            let speech_model = rt
                .speech
                .status()
                .map_err(|e| e.to_string())?
                .selected_model_id;
            let sharing = rt.context_sharing(&app).ok().map(|(_, sharing)| sharing);
            // The image test has no user flow, so it is not listed as a feature.
            let features = [
                ModelFeature::Dictation,
                ModelFeature::ExactExpansion,
                ModelFeature::TextRewrite,
                ModelFeature::SelectedTextReply,
                ModelFeature::ScreenshotUnderstanding,
            ]
            .into_iter()
            .map(|feature| {
                let mut facts = facts.clone();
                // Reviewing each screenshot is a step of using the feature, not setup.
                facts.preview_confirmed = true;
                let mut availability = evaluate_feature(feature, profile.as_ref(), &facts);
                if feature == ModelFeature::SelectedTextReply {
                    require_context_sharing(&mut availability, sharing);
                }
                availability
            })
            .collect();
            Ok(ModelAvailabilitySnapshot {
                speech_model,
                vision_profile: profile.as_ref().filter(|p| p.adapter_images).cloned(),
                text_profile: profile,
                connection: facts.connection,
                quota: facts.quota,
                features,
            })
        })
    })
    .await
    .map_err(|_| "Availability worker unavailable.".to_string())?
}
#[cfg(test)]
mod tests;
