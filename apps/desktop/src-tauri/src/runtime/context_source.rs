//! Explicit foreground context capture shared by selected text and focused window text,
//! independent of insertion authority. Each kind keeps its own host, grant, command and event.
use super::*;
use jargon_domain::context_source::{ContextSource, DispatchEvidence};
use jargon_domain::selection_context::SelectionConnection;
use jargon_insertion::context_source::{
    Consent, ContextMode, ContextRoute, RouteBinding, SourcePolicy,
};

/// Where the two kinds differ in the runtime: their slot in [`Authority`], what else a
/// change invalidates, and how their commands and errors are named.
pub(super) trait RuntimeSource: ContextSource {
    type HostCommand: serde::de::DeserializeOwned;
    type HostView: Serialize + Clone;
    const MESSAGES: Messages;
    /// Event that carries the host view to the main window.
    const EVENT: &'static str;
    fn grant(binding: RouteBinding) -> Result<Consent<Self>, Self::Error>;
    fn host(a: &mut Authority) -> &mut ContextHost<Self>;
    /// Run under the authority lock whenever this kind's grant or context is dropped,
    /// after the kind's own host is cleared.
    fn invalidate_dependents(a: &mut Authority);
    /// Run before a new capture of this kind replaces the other source.
    fn before_capture(a: &mut Authority);
    fn host_view(
        context: Self::View,
        connection: Option<SelectionConnection>,
        consent_granted: bool,
    ) -> Self::HostView;
    fn command(command: Self::HostCommand) -> HostCommand;
}

/// Every user-facing error a kind's commands can return, each a complete sentence.
pub(super) struct Messages {
    pub(super) too_long: &'static str,
    pub(super) unsupported: &'static str,
    pub(super) connection_changed: &'static str,
    pub(super) grant_needs_jargonize: &'static str,
    pub(super) worker_failed: &'static str,
    pub(super) capture_needs_jargonize: &'static str,
    pub(super) approve_first: &'static str,
    pub(super) no_prior_source: &'static str,
    /// Follows the freeze error: "<error>. <refresh_or_omit>".
    pub(super) refresh_or_omit: &'static str,
}

/// A kind's host command, without its contract type.
pub(super) enum HostCommand {
    Get(DictationKey),
    Grant(DictationKey, SelectionConnection),
    Revoke(DictationKey),
    /// A refresh re-reads the same source for kinds that require it.
    Capture {
        session: DictationKey,
        refresh: bool,
    },
    Omit(DictationKey),
}

pub(super) struct ContextHost<K: ContextSource> {
    pub(super) state: jargon_domain::context_source::ContextState<K>,
    pub(super) grant: Option<SelectionConnection>,
    pub(super) policy: SourcePolicy<K>,
    /// Reply facts for the text attached to the current request, so a screenshot reply can
    /// name the same message the text does. Rebuilt on every attach; only window text has them.
    pub(super) grounding: Option<jargon_compose::ReplyGrounding>,
    /// The focused field read with that text, for the same purpose.
    pub(super) destination: Option<jargon_compose::DestinationContext>,
}
impl<K: ContextSource> Default for ContextHost<K> {
    #[expect(
        clippy::expect_used,
        reason = "a constant revision with no exclusions is always a valid source policy"
    )]
    fn default() -> Self {
        Self {
            state: Default::default(),
            grant: None,
            // Functional by default: any app is a source except the
            // secure contexts in jargon_insertion::secure_sources; secure fields are
            // refused natively at capture time.
            policy: SourcePolicy::open_except(1, vec![]).expect("default source policy"),
            grounding: None,
            destination: None,
        }
    }
}
impl<K: RuntimeSource> ContextHost<K> {
    pub(super) fn clear(&mut self) {
        self.state.clear();
        self.grant = None;
        self.grounding = None;
        self.destination = None;
    }
    pub(super) fn consent(&self, connection: Option<&SelectionConnection>) -> Option<Consent<K>> {
        let current = connection?;
        if self.grant.as_ref() != Some(current) {
            return None;
        }
        let route = match current.route.as_str() {
            "bundled_local" => ContextRoute::BundledLocal,
            "loopback" => ContextRoute::Loopback,
            "direct_api" => ContextRoute::DirectApi,
            "openrouter" => ContextRoute::OpenRouter,
            "anthropic_api" => ContextRoute::AnthropicApi,
            "chatgpt" => ContextRoute::Chatgpt,
            "local_cli" => ContextRoute::LocalCli,
            _ => return None,
        };
        K::grant(RouteBinding {
            route,
            profile_id: current.profile_id.clone(),
            model_revision: current.model_revision,
            approved_origin: current.origin.clone(),
            consent_revision: current.consent_revision,
        })
        .ok()
    }
}
pub(super) fn mode(preferences: &jargon_vault::Preferences, literal: bool) -> ContextMode {
    if literal {
        ContextMode::Literal
    } else if preferences.mode == jargon_vault::Mode::Jargon {
        ContextMode::Jargonize
    } else {
        ContextMode::Dictate
    }
}
impl Runtime {
    /// The rewriting connection a context grant is bound to; the same for both kinds.
    pub(super) fn context_connection(
        &self,
        app: &tauri::AppHandle,
    ) -> Result<SelectionConnection, String> {
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let c = self.rewrite_connection()?;
        let (_, model) = self.rewrite_labels()?;
        let route = if self.is_router() {
            "openrouter"
        } else if self.is_direct() {
            "direct_api"
        } else if self.is_anthropic() {
            "anthropic_api"
        } else if self.is_chatgpt() {
            "chatgpt"
        } else if self.is_cli() {
            "local_cli"
        } else if self.is_bundled() {
            "bundled_local"
        } else {
            "loopback"
        };
        Ok(SelectionConnection {
            profile_id: c.connection_profile_id,
            model_revision: c.model_profile_revision,
            origin: c.approved_origin,
            model,
            route: route.into(),
            consent_revision: self.rewrite_consent_revision()?,
            settings_revision: settings.revision,
            connection_nonce: c.route_consent_reference,
        })
    }
    pub(super) fn clear_context<K: RuntimeSource>(&self, app: &tauri::AppHandle) {
        if let Ok(mut a) = self.authority() {
            K::host(&mut a).clear();
            K::invalidate_dependents(&mut a);
            a.composition.clear();
        }
        self.publish_context::<K>(app);
        self.publish_composition(app);
    }
    /// Drops both kinds' grants and captures, for a settings change that may move either.
    pub(crate) fn clear_context_sources(&self, app: &tauri::AppHandle) {
        self.clear_context::<jargon_insertion::selection_context::SelectionKind>(app);
        self.clear_context::<jargon_insertion::window_context::WindowKind>(app);
    }
    pub(super) fn publish_context<K: RuntimeSource>(&self, app: &tauri::AppHandle) {
        if let Ok(Some(key)) = self.snapshot().map(|s| s.session) {
            if let Ok(view) = self.context_view::<K>(app, &key) {
                let _ = app.emit_to("main", K::EVENT, view);
            }
        }
    }
    fn context_view<K: RuntimeSource>(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> Result<K::HostView, String> {
        let preferences = app
            .state::<crate::settings::SettingsState>()
            .snapshot()?
            .preferences;
        let connection = self.context_connection(app).ok();
        let mut a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        if mode(
            &a.session_preferences(key, &preferences),
            a.mapping_options.literal,
        ) != ContextMode::Jargonize
            || K::host(&mut a)
                .grant
                .as_ref()
                .is_some_and(|g| Some(g) != connection.as_ref())
        {
            K::host(&mut a).clear();
            K::invalidate_dependents(&mut a);
        }
        let host = K::host(&mut a);
        let consent = host.consent(connection.as_ref());
        let policy = host.policy.clone();
        let context = host.state.view(key, &policy, consent.as_ref());
        Ok(K::host_view(context, connection, consent.is_some()))
    }
    /// Runs on the native shell worker while the external source is still foreground.
    pub(super) fn capture_context<K: RuntimeSource>(
        &self,
        app: &tauri::AppHandle,
        previous: DictationKey,
        refresh: bool,
    ) -> Result<(), String> {
        let preferences = app
            .state::<crate::settings::SettingsState>()
            .snapshot()?
            .preferences;
        let connection = self.context_connection(app)?;
        let (work, next) = {
            let mut a = self.authority()?;
            a.coordinator
                .text(&previous, false)
                .map_err(|e| e.message)?;
            let permit = self.admit_model_feature(
                app,
                &a,
                jargon_domain::model_capabilities::ModelFeature::SelectedTextReply,
                jargon_domain::model_capabilities::FeatureStage::Capture,
            )?;
            self.validate_model_feature(app, &a, &permit)?;
            let current_mode = mode(
                &a.session_preferences(&previous, &preferences),
                a.mapping_options.literal,
            );
            if current_mode != ContextMode::Jargonize {
                return Err(K::MESSAGES.capture_needs_jargonize.into());
            }
            let host = K::host(&mut a);
            let consent = host
                .consent(Some(&connection))
                .ok_or(K::MESSAGES.approve_first)?;
            let policy = host.policy.clone();
            if K::refreshes_same_source() {
                if refresh && !host.state.can_refresh() {
                    return Err(K::MESSAGES.no_prior_source.into());
                }
                if !refresh {
                    host.state.choose_new_source();
                }
            }
            K::before_capture(&mut a);
            let next = a
                .coordinator
                .revise_context(&previous)
                .map_err(|e| e.message)?;
            a.composition.clear();
            a.output.invalidate_pending();
            a.cleanup = None;
            let work = K::host(&mut a)
                .state
                .begin_capture(&previous, &next, current_mode, policy, Some(consent))
                .map_err(|e| K::message(e).to_string())?;
            (work, next)
        };
        // Publish the new key/Capturing state so Omit can cancel this work. Events
        // must not activate Jargon's window or change the external source focus.
        if let Ok(snapshot) = self.snapshot() {
            let _ = app.emit_to("main", "dictation-snapshot-v2", snapshot);
        }
        self.publish_context::<K>(app);
        let started = Instant::now();
        let result = work.run();
        let latest = self.context_connection(app).ok();
        {
            let mut a = self.authority()?;
            a.coordinator.text(&next, false).map_err(|e| e.message)?;
            let host = K::host(&mut a);
            let consent = host.consent(latest.as_ref());
            let policy = host.policy.clone();
            let ready = host
                .state
                .finish_capture(result, &next, &policy, consent.as_ref())
                .is_ok_and(|_| host.state.is_ready());
            super::diagnostics::record(
                app,
                jargon_domain::diagnostics::DiagnosticStage::Context,
                if ready {
                    jargon_domain::diagnostics::DiagnosticOutcome::Succeeded
                } else {
                    jargon_domain::diagnostics::DiagnosticOutcome::Failed
                },
                super::diagnostics::elapsed(started),
            );
        }
        self.publish(app);
        self.publish_context::<K>(app);
        Ok(())
    }
    /// Freezes the current capture of this kind for the request being prepared.
    pub(super) fn freeze_context<K: RuntimeSource>(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
    ) -> Result<DispatchEvidence<K>, String> {
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let connection = self.context_connection(app)?;
        let current_mode = mode(
            &a.session_preferences(key, &settings.preferences),
            a.mapping_options.literal,
        );
        let host = K::host(a);
        let consent = host.consent(Some(&connection));
        host.state
            .freeze(key, current_mode, &host.policy, consent.as_ref())
            .map_err(|e| format!("{}. {}", K::message(e), K::MESSAGES.refresh_or_omit))?
            .for_dispatch(key, current_mode, &host.policy, consent.as_ref())
            .map_err(|e| K::message(e).to_string())
    }
    /// Binds frozen evidence to the request, under its own freshness deadline.
    pub(super) fn apply_context<K: RuntimeSource>(
        &self,
        a: &mut Authority,
        evidence: DispatchEvidence<K>,
        request: &mut jargon_compose::ComposeRequestV1,
        cancel: &jargon_sync::CancellationToken,
    ) -> Result<(), String> {
        cancel.restrict_deadline(evidence.deadline().map_err(|e| K::message(e).to_string())?);
        let host = K::host(a);
        (host.grounding, host.destination) = evidence.reply_facts();
        evidence
            .apply(request)
            .map_err(|e| K::message(e).to_string())
    }
}
pub(super) async fn context_ipc<K: RuntimeSource>(
    app: tauri::AppHandle,
    payload: String,
) -> Result<K::HostView, String> {
    let command: K::HostCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        8192,
        K::MESSAGES.too_long,
        K::MESSAGES.unsupported,
    )?;
    let rt = app.state::<Runtime>().inner().clone();
    let key = match K::command(command) {
        HostCommand::Get(session) => return rt.context_view::<K>(&app, &session),
        HostCommand::Grant(session, connection) => {
            let current = rt.context_connection(&app)?;
            if current != connection {
                return Err(K::MESSAGES.connection_changed.into());
            }
            let prefs = app
                .state::<crate::settings::SettingsState>()
                .snapshot()?
                .preferences;
            let mut a = rt.authority()?;
            a.coordinator.text(&session, false).map_err(|e| e.message)?;
            if mode(
                &a.session_preferences(&session, &prefs),
                a.mapping_options.literal,
            ) != ContextMode::Jargonize
            {
                return Err(K::MESSAGES.grant_needs_jargonize.into());
            }
            let next = a
                .coordinator
                .revise_context(&session)
                .map_err(|e| e.message)?;
            K::host(&mut a).clear();
            K::invalidate_dependents(&mut a);
            K::host(&mut a).grant = Some(current);
            a.composition.clear();
            a.output.invalidate_pending();
            next
        }
        HostCommand::Revoke(session) => {
            let mut a = rt.authority()?;
            let next = a
                .coordinator
                .revise_context(&session)
                .map_err(|e| e.message)?;
            K::host(&mut a).clear();
            K::invalidate_dependents(&mut a);
            a.composition.clear();
            a.output.invalidate_pending();
            next
        }
        HostCommand::Omit(session) => {
            let mut a = rt.authority()?;
            let next = a
                .coordinator
                .revise_context(&session)
                .map_err(|e| e.message)?;
            K::host(&mut a)
                .state
                .omit(&session, &next)
                .map_err(|e| K::message(e).to_string())?;
            a.composition.clear();
            a.output.invalidate_pending();
            next
        }
        HostCommand::Capture { session, refresh } => {
            let handle = app.clone();
            let worker = rt.clone();
            tauri::async_runtime::spawn_blocking(move || {
                worker.capture_context::<K>(&handle, session, refresh)
            })
            .await
            .map_err(|_| K::MESSAGES.worker_failed)??;
            rt.snapshot()?.session.ok_or("Session unavailable.")?
        }
    };
    rt.publish(&app);
    rt.publish_context::<K>(&app);
    rt.context_view::<K>(&app, &key)
}

#[cfg(test)]
mod consent_binding_tests {
    use super::*;
    use jargon_insertion::selection_context::SelectionKind;
    use jargon_insertion::window_context::WindowKind;
    #[test]
    fn grant_dispatch_uses_provider_revision_and_revokes_on_settings_or_route_change() {
        fn run<K: RuntimeSource>() {
            for (route, consent_revision) in [
                ("loopback", 0),
                ("bundled_local", 0),
                ("direct_api", 9),
                ("openrouter", 9),
                ("anthropic_api", 9),
                ("chatgpt", 3),
                ("local_cli", 1),
            ] {
                let current = SelectionConnection {
                    profile_id: "fixture".into(),
                    model_revision: 1,
                    origin: "http://127.0.0.1:8080".into(),
                    model: "fixture".into(),
                    route: route.into(),
                    consent_revision,
                    settings_revision: 41,
                    connection_nonce: "grant-1".into(),
                };
                let mut host = ContextHost::<K>::default();
                assert!(host.consent(Some(&current)).is_none());
                host.grant = Some(current.clone());
                let grant = host.consent(Some(&current)).expect("explicit grant");
                let connection = jargon_compose::Connection {
                    connection_profile_id: current.profile_id.clone(),
                    model_profile_revision: current.model_revision,
                    approved_origin: current.origin.clone(),
                    tokenizer_revision: "fixture".into(),
                    credential_reference: None,
                    route_consent_reference: current.connection_nonce.clone(),
                    context_tokens: 4096,
                    output_tokens: 512,
                };
                let key = DictationKey {
                    session_id: "fixture".into(),
                    generation: 1,
                    revision_id: 1,
                };
                let mut request = jargon_domain::composition_request::build_request(
                    &key,
                    1,
                    "Synthetic fixture".into(),
                    &jargon_vault::Preferences::default(),
                    41,
                    Default::default(),
                    connection,
                    None,
                    false,
                    false,
                )
                .unwrap();
                request.policy.consent_revision = consent_revision;
                jargon_domain::context_source::validate_route::<K>(grant.binding(), &request)
                    .unwrap();
                request.policy.consent_revision = 41;
                assert!(jargon_domain::context_source::validate_route::<K>(
                    grant.binding(),
                    &request
                )
                .is_err());
                let mut changed = current.clone();
                changed.settings_revision += 1;
                assert!(host.consent(Some(&changed)).is_none());
                changed = current.clone();
                changed.consent_revision += 1;
                assert!(host.consent(Some(&changed)).is_none());
                changed = current.clone();
                changed.connection_nonce = "grant-2".into();
                assert!(host.consent(Some(&changed)).is_none());
                host.clear();
                assert!(host.consent(Some(&current)).is_none());
            }
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
    /// Each message is written out whole per kind; this pins them to the sentences the
    /// commands returned when they were assembled from the kind's name.
    #[test]
    fn every_message_is_the_sentence_each_kind_returned_before() {
        fn run<K: RuntimeSource>(name: &str, noun: &str, access: &str, refresh: &str) {
            let m = K::MESSAGES;
            assert_eq!(m.too_long, format!("{name} command exceeds its limit."));
            assert_eq!(m.unsupported, format!("Unsupported {noun} command."));
            assert_eq!(
                m.connection_changed,
                format!("Connection changed. Review {access} access again.")
            );
            assert_eq!(
                m.grant_needs_jargonize,
                format!("{name} requires Jargonize without Literal.")
            );
            assert_eq!(m.worker_failed, format!("{name} worker failed."));
            assert_eq!(
                m.capture_needs_jargonize,
                format!("Use Jargonize without Literal for {noun} context.")
            );
            assert_eq!(
                m.approve_first,
                format!("Approve {access} access for the current connection in Review first.")
            );
            assert_eq!(
                m.no_prior_source,
                format!("No prior {noun} source is available. Explicitly capture a new source.")
            );
            assert_eq!(
                m.refresh_or_omit,
                format!("Refresh {refresh} or explicitly omit it.")
            );
        }
        run::<SelectionKind>("Selection", "selection", "selected-text", "selected text");
        run::<WindowKind>("Window", "window", "window-text", "focused visible text");
    }
    /// Revoking or clearing either kind must end a reply bound to text it captured, so
    /// the reply cannot send that text after access is withdrawn.
    #[test]
    fn dropping_either_kind_ends_a_reply_bound_to_its_text() {
        fn run<K: RuntimeSource>() {
            let root = tempfile::tempdir().unwrap();
            let path = std::fs::canonicalize(root.path()).unwrap();
            let rt = Runtime::with_rewrite_root(
                path.join("speech"),
                path.join("rewriting"),
                Arc::new(crate::chatgpt::ChatgptState::default()),
            )
            .unwrap();
            let mut a = rt.authority().unwrap();
            let key = a
                .coordinator
                .begin("fixture".into(), "fixture".into())
                .unwrap();
            let connection = jargon_domain::reply::ReplyConnection {
                profile_id: "fixture".into(),
                model_revision: 1,
                origin: "http://127.0.0.1:8080".into(),
                model: "fixture".into(),
                route: "loopback".into(),
                consent_revision: 0,
                settings_revision: 1,
                connection_nonce: "fixture".into(),
            };
            a.reply
                .state
                .bind_native(
                    &key,
                    jargon_domain::reply::NativeReplySnapshot {
                        context_id: "fixture-context".into(),
                        source_fingerprint: format!("{}:fixture-context", K::IDENTITY),
                        label: "Synthetic message".into(),
                        text: "Synthetic message text.".into(),
                        method: K::METHOD.into(),
                        age_ms: 0,
                        grounding: None,
                        destination: None,
                    },
                    connection,
                )
                .unwrap();
            assert!(a.reply.state.source_deadline("fixture-context").is_some());
            K::host(&mut a).clear();
            K::invalidate_dependents(&mut a);
            assert!(a.reply.state.source_deadline("fixture-context").is_none());
            assert!(a.reply.state.requested_for(&key));
        }
        run::<SelectionKind>();
        run::<WindowKind>();
    }
}
