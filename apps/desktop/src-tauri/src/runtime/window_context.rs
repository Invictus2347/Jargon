//! Explicit foreground window-text capture, independent of insertion authority.
use super::context_source::{ContextHost, HostCommand, Messages, RuntimeSource};
use super::*;
use jargon_domain::context_source::ContextSource;
use jargon_domain::window_context::*;
use jargon_insertion::window_context::{
    WindowConsent, WindowError, WindowKind, WindowRouteBinding,
};

pub(super) type WindowHost = ContextHost<WindowKind>;

impl RuntimeSource for WindowKind {
    type HostCommand = WindowHostCommand;
    type HostView = WindowHostView;
    const MESSAGES: Messages = Messages {
        too_long: "Window command exceeds its limit.",
        unsupported: "Unsupported window command.",
        connection_changed: "Connection changed. Review window-text access again.",
        grant_needs_jargonize: "Window requires Jargonize without Literal.",
        worker_failed: "Window worker failed.",
        capture_needs_jargonize: "Use Jargonize without Literal for window context.",
        approve_first: "Approve window-text access for the current connection in Review first.",
        no_prior_source: "No prior window source is available. Explicitly capture a new source.",
        refresh_or_omit: "Refresh focused visible text or explicitly omit it.",
    };
    const EVENT: &'static str = "window-context-v1";
    fn grant(binding: WindowRouteBinding) -> Result<WindowConsent, WindowError> {
        WindowConsent::window_text_grant(binding)
    }
    fn host(a: &mut Authority) -> &mut WindowHost {
        &mut a.window
    }
    /// Dropping window text ends a reply bound to it. Unlike selected text it keeps the
    /// screenshot it rides along with, which stands on its own without it.
    fn invalidate_dependents(a: &mut Authority) {
        a.invocation.revoke();
        a.preparation.clear();
        a.invalidate_reply();
    }
    /// A new window read replaces the selection as the source and ends the screenshot and
    /// reply it would pair with; selected text never pairs with either.
    fn before_capture(a: &mut Authority) {
        a.invalidate_screenshot();
        a.invalidate_reply();
        a.selection.clear();
    }
    fn host_view(
        context: WindowContextView,
        connection: Option<WindowConnection>,
        consent_granted: bool,
    ) -> WindowHostView {
        WindowHostView {
            context,
            connection,
            consent_granted,
            source_qualified: true,
            unavailable_reason: None,
        }
    }
    fn command(command: WindowHostCommand) -> HostCommand {
        match command {
            WindowHostCommand::Get { session } => HostCommand::Get(session),
            WindowHostCommand::Grant {
                session,
                connection,
            } => HostCommand::Grant(session, connection),
            WindowHostCommand::Revoke { session } => HostCommand::Revoke(session),
            WindowHostCommand::Context { command } => match command {
                WindowContextCommand::Get { session } => HostCommand::Get(session),
                WindowContextCommand::Omit { session } => HostCommand::Omit(session),
                WindowContextCommand::Capture { session } => HostCommand::Capture {
                    session,
                    refresh: false,
                },
                WindowContextCommand::Refresh { session } => HostCommand::Capture {
                    session,
                    refresh: true,
                },
            },
        }
    }
}
impl Runtime {
    /// Runs on the native shell worker while the external source is still foreground.
    pub(crate) fn capture_window(
        &self,
        app: &tauri::AppHandle,
        previous: DictationKey,
        refresh: bool,
    ) -> Result<(), String> {
        self.capture_context::<WindowKind>(app, previous, refresh)
    }
    /// Called under native authority after revision rebasing, before preparing a request.
    pub(super) fn attach_window(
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
            .retain(|item| item.method != WindowKind::METHOD);
        a.window.grounding = None;
        a.window.destination = None;
        if request.controls.context_scope == WindowKind::SCOPE {
            request.controls.context_scope = jargon_compose::ContextScope::Off;
        }
        if !a.window.state.requested_for(key) {
            return Ok(());
        }
        // A screenshot session carries window text only as a companion. When that text has
        // expired or changed, the image still goes alone, as it did before pairing existed;
        // the text is never silently re-read.
        if self.pairs_text_with_image(a, key) {
            return match self.freeze_context::<WindowKind>(app, a, key) {
                Ok(evidence) => self.apply_context(a, evidence, request, cancel),
                Err(_) => {
                    a.window.clear();
                    a.image.notice =
                        "The window text expired, so only the screenshot is used. Capture again to include both."
                            .into();
                    Ok(())
                }
            };
        }
        let evidence = self.freeze_context::<WindowKind>(app, a, key)?;
        self.apply_context(a, evidence, request, cancel)
    }
    /// True when the window text rides along with a screenshot instead of being the source.
    fn pairs_text_with_image(&self, a: &Authority, key: &DictationKey) -> bool {
        a.contextual.is_screenshot(key) && a.image.requested_for(key)
    }
}
#[tauri::command]
pub async fn window_ipc(app: tauri::AppHandle, payload: String) -> Result<WindowHostView, String> {
    super::context_source::context_ipc::<WindowKind>(app, payload).await
}
