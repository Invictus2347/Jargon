//! Explicit foreground selected-text capture, independent of insertion authority.
use super::context_source::{ContextHost, HostCommand, Messages, RuntimeSource};
use super::*;
use jargon_domain::context_source::ContextSource;
use jargon_domain::selection_context::*;
use jargon_insertion::selection_context::{
    RouteBinding, RouteConsent, SelectionError, SelectionKind,
};

pub(super) type SelectionHost = ContextHost<SelectionKind>;

impl RuntimeSource for SelectionKind {
    type HostCommand = SelectionHostCommand;
    type HostView = SelectionHostView;
    const MESSAGES: Messages = Messages {
        too_long: "Selection command exceeds its limit.",
        unsupported: "Unsupported selection command.",
        connection_changed: "Connection changed. Review selected-text access again.",
        grant_needs_jargonize: "Selection requires Jargonize without Literal.",
        worker_failed: "Selection worker failed.",
        capture_needs_jargonize: "Use Jargonize without Literal for selection context.",
        approve_first: "Approve selected-text access for the current connection in Review first.",
        no_prior_source: "No prior selection source is available. Explicitly capture a new source.",
        refresh_or_omit: "Refresh selected text or explicitly omit it.",
    };
    const EVENT: &'static str = "selection-context-v1";
    fn grant(binding: RouteBinding) -> Result<RouteConsent, SelectionError> {
        RouteConsent::selected_text_grant(binding)
    }
    fn host(a: &mut Authority) -> &mut SelectionHost {
        &mut a.selection
    }
    /// Dropping selected text ends the reply and screenshot work begun while it held.
    /// Unlike window text it leaves preparation alone: a plan never holds selected text,
    /// and clearing it would reset the user's preparation mode.
    fn invalidate_dependents(a: &mut Authority) {
        a.invalidate_screenshot();
        a.invalidate_reply();
    }
    /// A new selection replaces window text as the source and ends prepared work. Unlike a
    /// window read it keeps the screenshot, which selected text never accompanies.
    fn before_capture(a: &mut Authority) {
        a.window.clear();
        a.invocation.revoke();
        a.preparation.clear();
    }
    fn host_view(
        context: SelectionContextView,
        connection: Option<SelectionConnection>,
        consent_granted: bool,
    ) -> SelectionHostView {
        SelectionHostView {
            context,
            connection,
            consent_granted,
            source_qualified: true,
            unavailable_reason: None,
        }
    }
    fn command(command: SelectionHostCommand) -> HostCommand {
        match command {
            SelectionHostCommand::Get { session } => HostCommand::Get(session),
            SelectionHostCommand::Grant {
                session,
                connection,
            } => HostCommand::Grant(session, connection),
            SelectionHostCommand::Revoke { session } => HostCommand::Revoke(session),
            SelectionHostCommand::Context { command } => match command {
                SelectionContextCommand::Get { session } => HostCommand::Get(session),
                SelectionContextCommand::Omit { session } => HostCommand::Omit(session),
                // A selection refresh reads whatever is selected now.
                SelectionContextCommand::Capture { session }
                | SelectionContextCommand::Refresh { session } => HostCommand::Capture {
                    session,
                    refresh: false,
                },
            },
        }
    }
}
impl Runtime {
    /// Runs on the native shell worker while the external source is still foreground.
    pub(crate) fn capture_selection(
        &self,
        app: &tauri::AppHandle,
        previous: DictationKey,
    ) -> Result<(), String> {
        self.capture_context::<SelectionKind>(app, previous, false)
    }
    /// Called under native authority after revision rebasing, before preparing a request.
    pub(super) fn attach_selection(
        &self,
        app: &tauri::AppHandle,
        a: &mut Authority,
        key: &DictationKey,
        request: &mut jargon_compose::ComposeRequestV1,
        cancel: &jargon_sync::CancellationToken,
    ) -> Result<(), String> {
        // Never retry a cached plaintext context envelope.
        request
            .evidence
            .retain(|item| item.method != SelectionKind::METHOD);
        if request.controls.context_scope == SelectionKind::SCOPE {
            request.controls.context_scope = jargon_compose::ContextScope::Off;
        }
        if !a.selection.state.requested_for(key) {
            return Ok(());
        }
        let evidence = self.freeze_context::<SelectionKind>(app, a, key)?;
        self.apply_context(a, evidence, request, cancel)
    }
}
#[tauri::command]
pub async fn selection_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<SelectionHostView, String> {
    super::context_source::context_ipc::<SelectionKind>(app, payload).await
}
