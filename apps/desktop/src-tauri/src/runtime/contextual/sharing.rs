//! Whether screen text may be shared with the connected rewriter, and the status shown for it.
use super::*;

/// Fault code for missing screen-text consent: where the user grants it.
pub(in crate::runtime) fn consent_fault(sharing: TextSharing) -> Option<DictationFault> {
    match sharing {
        TextSharing::Local | TextSharing::Granted => None,
        TextSharing::Provider => Some(fault("context_provider_consent","Turn on \u{201c}Selected text and screen text\u{201d} for this provider in Providers first.")),
        TextSharing::Ask => Some(fault("context_consent","Allow sharing screen text with this rewriter in Settings \u{203a} General \u{203a} Use what\u{2019}s on screen first.")),
    }
}
/// The consent captured screen text needs before it may reach a rewriter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextSharing {
    /// The rewriter runs on this Mac; nothing leaves the device.
    Local,
    /// The user approved this exact route.
    Granted,
    /// A subscription or CLI route: approve it in the screen-context settings.
    Ask,
    /// An API route: its own "Also share" setting must include screen text.
    Provider,
}
/// Identifies one rewriter, and whether its approval was given with screenshots disclosed.
/// Approval of one key never carries to another, so a model that starts reading images needs
/// a fresh approval that says screenshots are shared too.
pub(in crate::runtime) fn route_key(
    connection: &SelectionConnection,
    covers_images: bool,
) -> String {
    let key = format!(
        "{}|{}|{}|{}",
        connection.route, connection.profile_id, connection.origin, connection.model
    );
    if covers_images {
        format!("{key}|images")
    } else {
        key
    }
}
/// Whether an approval stored in the screen settings covers this rewriter's screenshots: only
/// one given while the model read images, with that disclosed.
pub(in crate::runtime) fn approval_covers_images(
    connection: &SelectionConnection,
    reads_images: bool,
    approved: Option<&str>,
) -> bool {
    reads_images && approved == Some(route_key(connection, true).as_str())
}
pub(in crate::runtime) fn text_sharing(
    route: &str,
    provider_context_grant: bool,
    key: &str,
    approved: Option<&str>,
) -> TextSharing {
    match route {
        "bundled_local" | "loopback" => TextSharing::Local,
        "direct_api" | "openrouter" | "anthropic_api" => {
            if provider_context_grant {
                TextSharing::Granted
            } else {
                TextSharing::Provider
            }
        }
        // ChatGPT plan, local CLIs and anything unrecognised need an approval of this exact route.
        _ if approved == Some(key) => TextSharing::Granted,
        _ => TextSharing::Ask,
    }
}
impl Runtime {
    /// True when the selected API provider's own sharing grant covers screen text
    /// for exactly the current connection.
    pub(super) fn provider_context_grant(
        &self,
        connection: &SelectionConnection,
    ) -> Result<bool, String> {
        let matches =
            |revision: u32, profile: &str, profile_revision: u32, origin: &str, model: &str| {
                revision == connection.consent_revision
                    && profile == connection.profile_id
                    && profile_revision == connection.model_revision
                    && origin == connection.origin
                    && model == connection.model
            };
        if self.is_anthropic() {
            let grant = self
                .anthropic_service()?
                .snapshot()
                .map_err(crate::runtime::anthropic::describe)?
                .consent;
            return Ok(grant.is_some_and(|g| {
                g.classes.contains(&jargon_direct_api::DataClass::Context)
                    && matches(
                        g.revision,
                        &g.profile_id,
                        g.profile_revision,
                        &g.origin,
                        &g.model,
                    )
            }));
        }
        let snapshot = if self.is_router() {
            self.router_service()?
                .snapshot()
                .map_err(|e| e.to_string())?
                .connection
        } else if self.is_direct() {
            self.direct_service()?
                .snapshot()
                .map_err(|e| e.to_string())?
        } else {
            return Ok(false);
        };
        Ok(snapshot.consent.is_some_and(|g| {
            g.classes.contains(&jargon_direct_api::DataClass::Context)
                && matches(
                    g.revision,
                    &g.profile_id,
                    g.profile_revision,
                    &g.origin,
                    &g.model,
                )
        }))
    }
    /// Where captured screen text would go and whether the user has agreed to that.
    pub(in crate::runtime) fn context_sharing(
        &self,
        app: &tauri::AppHandle,
    ) -> Result<(SelectionConnection, TextSharing), String> {
        let connection = self.context_connection(app)?;
        let approved = app
            .state::<crate::settings::SettingsState>()
            .snapshot()?
            .preferences
            .context_share_route;
        let provider = self.provider_context_grant(&connection).unwrap_or(false);
        let sharing = text_sharing(
            &connection.route,
            provider,
            &self.share_key(&connection),
            approved.as_deref(),
        );
        Ok((connection, sharing))
    }
    /// The key an approval in the screen settings stores for this rewriter. A ChatGPT sign-in's
    /// approval also covers the window screenshot when its model reads images, so the key says
    /// which was disclosed.
    pub(in crate::runtime) fn share_key(&self, connection: &SelectionConnection) -> String {
        route_key(connection, self.is_chatgpt() && self.accepts_images())
    }
    /// The selected rewriter reads images (see `vision_support`).
    pub(crate) fn accepts_images(&self) -> bool {
        self.vision_support().capable()
    }
    /// Who the selected rewriter is, as the user knows it from the Providers page.
    pub(in crate::runtime) fn rewriter_provider(&self) -> &'static str {
        if self.is_router() {
            "OpenRouter"
        } else if self.is_direct() {
            "OpenAI API"
        } else if self.is_anthropic() {
            "Anthropic API"
        } else if self.is_chatgpt() {
            "ChatGPT sign-in"
        } else if let Some(provider) = self.cli_provider() {
            provider.name()
        } else if self.is_bundled() {
            "On-device model"
        } else {
            "Local server"
        }
    }
    pub(in crate::runtime) fn context_status(&self, app: &tauri::AppHandle) -> ContextStatus {
        let Ok((connection, sharing)) = self.context_sharing(app) else {
            return ContextStatus::default();
        };
        let vision = self.vision_support();
        // Read from the providers' own snapshots: this runs on every permission poll.
        let image_sharing = if self.is_chatgpt() {
            app.state::<crate::settings::SettingsState>()
                .snapshot()
                .ok()
                .is_some_and(|s| {
                    approval_covers_images(
                        &connection,
                        vision.capable(),
                        s.preferences.context_share_route.as_deref(),
                    )
                })
        } else if self.is_anthropic() {
            self.anthropic_service()
                .ok()
                .and_then(|s| s.snapshot().ok())
                .and_then(|s| s.consent)
                .is_some_and(|g| g.classes.contains(&jargon_direct_api::DataClass::Image))
        } else {
            let remote = if self.is_router() {
                self.router_service()
                    .ok()
                    .and_then(|s| s.snapshot().ok())
                    .map(|s| s.connection)
            } else if self.is_direct() {
                self.direct_service().ok().and_then(|s| s.snapshot().ok())
            } else {
                None
            };
            remote
                .and_then(|s| s.consent)
                .is_some_and(|g| g.classes.contains(&jargon_direct_api::DataClass::Image))
        };
        ContextStatus {
            rewriter: Some(connection.model.clone()),
            provider: Some(self.rewriter_provider().into()),
            route_key: Some(self.share_key(&connection)),
            text_sharing: Some(sharing),
            images: vision.capable(),
            vision: Some(vision),
            image_sharing,
        }
    }
    pub(super) fn contextual_text_consent(&self, app: &tauri::AppHandle) -> Result<(), String> {
        match consent_fault(self.context_sharing(app)?.1) {
            None => Ok(()),
            Some(failure) => Err(failure.message),
        }
    }
}
