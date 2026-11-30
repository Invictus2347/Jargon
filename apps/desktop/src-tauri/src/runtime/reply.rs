//! Explicit reply source/stance controls. All output remains reviewed and Copy only.
use super::*;
use jargon_compose::{ReplySourceKind, ReplyStance};
use jargon_domain::context_source::ContextSource;
use jargon_domain::reply::*;
use jargon_insertion::selection_context::SelectionKind;
use jargon_insertion::window_context::WindowKind;
#[derive(Default)]
pub(super) struct ReplyHost {
    pub(super) state: ReplyState,
    pub(super) grant: Option<ReplyConnection>,
}
impl ReplyHost {
    pub(super) fn clear(&mut self) {
        self.state.clear();
        self.grant = None;
    }
}
impl Runtime {
    /// Explicit native action: capture while the external selection still has focus.
    pub(crate) fn capture_selected_reply(&self, app: &tauri::AppHandle) -> Result<(), String> {
        let previous = self
            .snapshot()?
            .session
            .ok_or("Create a reply instruction first, then select the source message.")?;
        let connection = self.reply_connection(app)?;
        {
            let mut a = self.authority()?;
            if a.reply.grant.as_ref() != Some(&connection) {
                return Err("Approve reply-source processing in Review first.".into());
            }
            a.reply.state.fail(&previous, "Source capture is pending. Compose remains unavailable until a source and stance are chosen.".into());
        }
        self.capture_context::<SelectionKind>(app, previous, false)?;
        let key = self.snapshot()?.session.ok_or("Reply session changed.")?;
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let snapshot = {
            let mut a = self.authority()?;
            let text = a.coordinator.text(&key, false).map_err(|e| e.message)?;
            let mut request = jargon_domain::composition_request::build_request(
                &key,
                1,
                text,
                &settings.preferences,
                settings.revision,
                jargon_domain::composition_request::ComposeOptions::default(),
                self.rewrite_connection()?,
                None,
                false,
                false,
            )?;
            let cancel = jargon_sync::CancellationToken::new();
            self.attach_selection(app, &mut a, &key, &mut request, &cancel)?;
            let source = request
                .evidence
                .into_iter()
                .find(|e| e.method == SelectionKind::METHOD)
                .ok_or("Selected source unavailable. Provide one message manually.")?;
            NativeReplySnapshot {
                context_id: source.id,
                source_fingerprint: source.source_identity,
                label: "Selected message".into(),
                text: source.text,
                method: source.method,
                age_ms: source.age_ms,
                grounding: None,
                destination: None,
            }
        };
        self.bind_native_reply_source(app, key, snapshot)?;
        self.publish(app);
        Ok(())
    }

    pub(super) fn reply_connection(
        &self,
        app: &tauri::AppHandle,
    ) -> Result<ReplyConnection, String> {
        let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
        let c = self.rewrite_connection()?;
        let (_, model) = self.rewrite_labels()?;
        Ok(ReplyConnection {
            profile_id: c.connection_profile_id,
            model_revision: c.model_profile_revision,
            origin: c.approved_origin,
            model,
            route: if self.is_router() {
                "openrouter"
            } else if self.is_direct() {
                "direct_api"
            } else if self.is_bundled() {
                "bundled_local"
            } else {
                "loopback"
            }
            .into(),
            consent_revision: self.rewrite_consent_revision()?,
            settings_revision: settings.revision,
            connection_nonce: c.route_consent_reference,
        })
    }
    fn reply_view(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> Result<ReplyHostView, String> {
        let connection = self.reply_connection(app).ok();
        let mut a = self.authority()?;
        a.coordinator.text(key, false).map_err(|e| e.message)?;
        if a.mapping_options.literal {
            a.invocation.revoke();
            if a.reply.state.requested_for(key) {
                a.reply.state.fail(key, "Literal mode cannot draft a contextual reply. Disable it and refresh, or explicitly omit reply mode.".into());
            }
        } else if a
            .reply
            .grant
            .as_ref()
            .is_some_and(|grant| Some(grant) != connection.as_ref())
        {
            a.reply.grant = None;
            a.invocation.revoke();
            if a.reply.state.requested_for(key) {
                a.reply.state.fail(key, "The processing connection changed. Reapprove and explicitly refresh the source before replying.".into());
            }
        }
        let granted = connection.is_some() && a.reply.grant.as_ref() == connection.as_ref();
        let context = a
            .reply
            .state
            .view(key, if granted { connection.as_ref() } else { None });
        Ok(ReplyHostView {
            snapshot: a.coordinator.snapshot(),
            context,
            connection,
            consent_granted: granted,
            native_source_available: false,
        })
    }
    /// Root invokes after native Selection/Window evidence attachment, before compilation/dispatch.
    pub(super) fn attach_reply(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
        request: &mut jargon_compose::ComposeRequestV1,
        cancel: &jargon_sync::CancellationToken,
    ) -> Result<(), String> {
        request.request.reply_task = None;
        request.evidence.retain(|e| e.method != "reply_manual");
        if !a.reply.state.requested_for(key) {
            return Ok(());
        }
        if a.mapping_options.literal {
            return Err("Literal mode cannot compose contextual replies.".into());
        }
        let connection = self.reply_connection(app)?;
        if a.reply.grant.as_ref() != Some(&connection) {
            return Err("Approve reply-source access for this processing connection first.".into());
        }
        let dispatch =
            a.reply
                .state
                .dispatch(key, &connection, &request.request.text, &request.evidence)?;
        cancel.restrict_deadline(dispatch.deadline);
        request.controls.mode = jargon_compose::Mode::Jargonize;
        request.controls.context_scope = if dispatch.evidence.method == WindowKind::METHOD {
            jargon_compose::ContextScope::ActiveWindow
        } else {
            jargon_compose::ContextScope::Selection
        };
        request.controls.capability_mode = jargon_compose::CapabilityMode::Off;
        request.capabilities.clear();
        request.request.intent = jargon_compose::Intent::FluentWriting;
        request.request.reply_task = Some(dispatch.task);
        request.evidence = vec![dispatch.evidence];
        Ok(())
    }
    /// Must be called by the native contextual entry path before it shows/activates a panel.
    /// The underlying broker must also retain and revalidate this exact source lease at dispatch.
    pub(crate) fn bind_native_reply_source(
        &self,
        app: &tauri::AppHandle,
        key: DictationKey,
        snapshot: NativeReplySnapshot,
    ) -> Result<(), String> {
        let connection = self.reply_connection(app)?;
        let mut a = self.authority()?;
        if !a.coordinator.is_current(&key) || a.mapping_options.literal {
            return Err("Reply session changed or Literal is enabled.".into());
        }
        if a.reply.grant.as_ref() != Some(&connection) {
            return Err("Approve reply-source processing before native capture.".into());
        }
        a.invocation.revoke();
        a.reply.state.bind_native(&key, snapshot, connection)?;
        a.composition.clear();
        a.output.clear();
        Ok(())
    }
}
/// A reply command is either a read or one change to the session's reply state.
enum Reply {
    Get(DictationKey),
    Change(DictationKey, ReplyChange),
}
enum ReplyChange {
    Grant(ReplyConnection),
    Revoke,
    Omit,
    SetManualSource {
        text: String,
        source_kind: ReplySourceKind,
        confirmed_single_message: bool,
    },
    ChooseSpan {
        start: u32,
        end: u32,
    },
    SetStance {
        stance: ReplyStance,
        custom: Option<String>,
    },
}
impl ReplyChange {
    fn from_command(command: ReplyCommand) -> Reply {
        let (session, change) = match command {
            ReplyCommand::Get { session } => return Reply::Get(session),
            ReplyCommand::Grant {
                session,
                connection,
            } => (session, Self::Grant(connection)),
            ReplyCommand::Revoke { session } => (session, Self::Revoke),
            ReplyCommand::Omit { session } => (session, Self::Omit),
            ReplyCommand::SetManualSource {
                session,
                text,
                source_kind,
                confirmed_single_message,
            } => (
                session,
                Self::SetManualSource {
                    text,
                    source_kind,
                    confirmed_single_message,
                },
            ),
            ReplyCommand::ChooseSpan {
                session,
                start,
                end,
            } => (session, Self::ChooseSpan { start, end }),
            ReplyCommand::SetStance {
                session,
                stance,
                custom,
            } => (session, Self::SetStance { stance, custom }),
        };
        Reply::Change(session, change)
    }
}
#[tauri::command]
pub fn reply_ipc(app: tauri::AppHandle, payload: String) -> Result<ReplyHostView, String> {
    let command: ReplyCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        20000,
        "Reply command exceeds its limit.",
        "Unsupported reply command.",
    )?;
    let rt = app.state::<Runtime>();
    let (previous, change) = match ReplyChange::from_command(command) {
        Reply::Get(session) => return rt.reply_view(&app, &session),
        Reply::Change(session, change) => (session, change),
    };
    let connection = rt.reply_connection(&app).ok();
    let next = {
        let mut a = rt.authority()?;
        a.coordinator
            .text(&previous, false)
            .map_err(|e| e.message)?;
        if a.mapping_options.literal && !matches!(change, ReplyChange::Revoke | ReplyChange::Omit) {
            return Err("Disable Literal before choosing a contextual reply.".into());
        }
        a.invocation.revoke();
        let next = a
            .coordinator
            .revise_context(&previous)
            .map_err(|e| e.message)?;
        a.composition.clear();
        a.output.clear();
        a.cleanup = None;
        let result = apply_change(&mut a, change, &previous, &next, &connection);
        if let Err(error) = result {
            a.reply.state.fail(&next, error);
        }
        next
    };
    rt.publish(&app);
    rt.publish_composition(&app);
    rt.reply_view(&app, &next)
}
/// One reply change, on a session already rebased from `previous` to `next`.
fn apply_change(
    a: &mut Authority,
    change: ReplyChange,
    previous: &DictationKey,
    next: &DictationKey,
    connection: &Option<jargon_domain::selection_context::SelectionConnection>,
) -> Result<(), String> {
    match change {
        ReplyChange::Grant(requested) => {
            if connection.as_ref() != Some(&requested) {
                return Err("The processing connection changed. Review its current identity before granting reply-source access.".into());
            }
            a.reply.state.fail(
                next,
                "Reply source processing approved. Choose a current source before composing."
                    .into(),
            );
            a.reply.grant = Some(requested);
        }
        ReplyChange::Revoke => {
            a.reply.grant = None;
            a.reply.state.fail(next, "Reply source access revoked. Omit reply mode explicitly or grant access and refresh.".into());
        }
        ReplyChange::Omit => {
            a.reply.state.omit(previous, next)?;
        }
        ReplyChange::SetManualSource {
            text,
            source_kind,
            confirmed_single_message,
        } => {
            let active = connection
                .as_ref()
                .filter(|current| a.reply.grant.as_ref() == Some(current))
                .ok_or("Approve source-message processing for the current connection first.")?;
            a.reply.state.set_manual(
                previous,
                next,
                text,
                source_kind,
                confirmed_single_message,
                active.clone(),
            )?;
            a.selection.clear();
            a.window.clear();
        }
        ReplyChange::ChooseSpan { start, end } => {
            a.selection
                .state
                .rebase_for_reply(previous, next)
                .map_err(|_| "Source lease changed.")?;
            a.window
                .state
                .rebase_for_reply(previous, next)
                .map_err(|_| "Source lease changed.")?;
            a.reply.state.choose_span(previous, next, start, end)?;
        }
        ReplyChange::SetStance { stance, custom } => {
            a.selection
                .state
                .rebase_for_reply(previous, next)
                .map_err(|_| "Source lease changed.")?;
            a.window
                .state
                .rebase_for_reply(previous, next)
                .map_err(|_| "Source lease changed.")?;
            a.reply
                .state
                .choose_stance(previous, next, stance, custom)?;
        }
    }
    Ok(())
}
