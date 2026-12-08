use crate::{VaultError, VaultResult};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Dictate,
    Jargon,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum EnhancementLevel {
    #[default]
    Low,
    Medium,
    High,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum Perspective {
    #[default]
    Auto,
    SoftwareEngineer,
    Founder,
    WebDesigner,
    Marketer,
    Physician,
    Lawyer,
    Researcher,
    ProductManager,
    Writer,
    GameDeveloper,
    AgenticEngineer,
    SocialMediaCreator,
    DataAnalyst,
    DevopsEngineer,
    AiVisualCreator,
    SecurityEngineer,
    Custom,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct StyleRule {
    pub id: String,
    pub body: String,
    pub enabled: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutBehavior {
    #[default]
    Hold,
    Toggle,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContextualSource {
    #[default]
    ReadableText,
    Screenshot,
}
/// Per-provider opt-in: hotkey rewrites are sent without the Send step.
/// Every route is off until the user turns it on, including the user's own
/// installed CLI: that route is opt-in and stays off the hotkey path until the
/// user allows it. Until then a hotkey rewrite waits for the Send step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS, Default)]
#[serde(default)]
#[serde(deny_unknown_fields)]
pub struct AutoSend {
    pub openai: bool,
    pub anthropic: bool,
    pub openrouter: bool,
    pub chatgpt: bool,
    pub claude_code: bool,
    pub codex: bool,
    // The other installed CLIs, one opt-in each (ids as in `local_cli::ADAPTERS`).
    pub grok: bool,
    pub antigravity: bool,
    pub gemini: bool,
    pub cursor: bool,
    pub opencode: bool,
    pub copilot: bool,
    pub qwen: bool,
    pub kimi: bool,
}
/// First-launch shortcuts. They deliberately avoid chords other tools already
/// own: Option+Space (Handy, Raycast, SuperWhisper), Control+Option (VoiceOver
/// VO keys, Rectangle), Control+Option+Space (input-source switching) and any
/// Command combination (app menus). Control+Shift+letter/Space is free in stock
/// macOS and in the common launchers. Strings use the stored accelerator form
/// shared by the Tauri parser and `src/shortcut.ts`.
pub const DEFAULT_DICTATION_SHORTCUT: &str = "Control+Shift+Space";
pub const DEFAULT_PROMPT_SHORTCUT: &str = "Control+Shift+P";
pub const DEFAULT_CONTEXTUAL_SHORTCUT: &str = "Control+Shift+C";
/// The shortcut the app shipped before non-colliding defaults existed.
pub const LEGACY_DICTATION_SHORTCUT: &str = "Alt+Space";
/// Current defaults generation. Saved data written before the field existed
/// reads as 0 (see `legacy_shortcut_defaults_version`) so a one-time migration
/// can adopt the defaults; new installs start at the current value.
/// 1: non-colliding default shortcuts. 2: the local CLI routes (Claude Code,
/// Codex) stopped defaulting to auto-send, so profiles saved before are reset.
pub const SHORTCUT_DEFAULTS_VERSION: u8 = 2;
fn legacy_shortcut_defaults_version() -> u8 {
    0
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(default)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub mode: Mode,
    pub mappings_enabled: bool,
    pub mapping_domain: Option<String>,
    pub dictation_shortcut: String,
    pub shortcut_behavior: ShortcutBehavior,
    pub cancel_shortcut: String,
    // Field-level defaults: a saved profile that predates these fields reads
    // them as unset (not as the new defaults) so the one-time shortcut
    // migration can check collisions before adopting a default.
    #[serde(default)]
    pub contextual_shortcut: Option<String>,
    #[serde(default)]
    pub plain_shortcut: Option<String>,
    #[serde(default)]
    pub prompt_shortcut: Option<String>,
    pub contextual_source: ContextualSource,
    pub contextual_capture_enabled: bool,
    /// The one rewriter the user approved to receive captured screen text, as a
    /// native route key. A different rewriter never inherits this approval.
    pub context_share_route: Option<String>,
    /// Command shortcut: stop at the review panel instead of pasting the result
    /// at the cursor. Off by default.
    pub command_review_before_insert: bool,
    pub input_device_id: Option<String>,
    pub open_at_login: bool,
    pub enhancement_level: EnhancementLevel,
    pub perspective: Perspective,
    pub style_rules: Vec<StyleRule>,
    pub output_intent: jargon_compose::Intent,
    pub tone: jargon_compose::Tone,
    pub text_format: jargon_compose::Format,
    pub text_length: jargon_compose::Length,
    pub locale: String,
    pub context_enabled: bool,
    pub history_enabled: bool,
    pub history_days: u8,
    pub auto_send: AutoSend,
    pub external_trigger: bool,
    /// Which generation of default shortcuts this profile has adopted. Absent
    /// in older saved data, which therefore reads as 0 and is migrated once.
    #[serde(default = "legacy_shortcut_defaults_version")]
    pub shortcut_defaults_version: u8,
    /// User-authored Prompt-mode roles, selected with `perspective: custom`.
    pub custom_roles: Vec<jargon_compose::CustomRole>,
    pub custom_role_id: Option<String>,
    /// The downloaded term-matching ("meaning") model the user turned on, by
    /// catalog id. `None`, the default, leaves cue selection to exact triggers.
    pub meaning_model_id: Option<String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: Mode::Dictate,
            mappings_enabled: true,
            mapping_domain: None,
            dictation_shortcut: DEFAULT_DICTATION_SHORTCUT.into(),
            shortcut_behavior: ShortcutBehavior::Hold,
            cancel_shortcut: "Escape".into(),
            contextual_shortcut: Some(DEFAULT_CONTEXTUAL_SHORTCUT.into()),
            plain_shortcut: None,
            prompt_shortcut: Some(DEFAULT_PROMPT_SHORTCUT.into()),
            contextual_source: ContextualSource::ReadableText,
            contextual_capture_enabled: false,
            context_share_route: None,
            command_review_before_insert: false,
            input_device_id: None,
            open_at_login: false,
            enhancement_level: EnhancementLevel::Low,
            perspective: Perspective::Auto,
            style_rules: Vec::new(),
            output_intent: jargon_compose::Intent::FluentWriting,
            tone: jargon_compose::Tone::Preserve,
            text_format: jargon_compose::Format::Preserve,
            text_length: jargon_compose::Length::Preserve,
            locale: "en-US".into(),
            context_enabled: false,
            history_enabled: false,
            history_days: 7,
            auto_send: AutoSend::default(),
            external_trigger: false,
            shortcut_defaults_version: SHORTCUT_DEFAULTS_VERSION,
            custom_roles: Vec::new(),
            custom_role_id: None,
            meaning_model_id: None,
        }
    }
}
/// Settings older versions saved that nothing reads: the speech and rewriter choices live with
/// their own services, and capability discovery is enabled per destination when it is set up.
const RETIRED: [&str; 3] = [
    "speech_model_id",
    "text_model_id",
    "capability_discovery_enabled",
];
impl Preferences {
    /// Reads a saved profile. Settings an older version saved and nothing reads any more are
    /// dropped, so that profile still loads; they are not written back.
    pub fn from_saved(json: &str) -> serde_json::Result<Self> {
        let mut value: serde_json::Value = serde_json::from_str(json)?;
        if let Some(saved) = value.as_object_mut() {
            for key in RETIRED {
                saved.remove(key);
            }
        }
        serde_json::from_value(value)
    }
    pub fn validate(&self) -> VaultResult<()> {
        if self
            .mapping_domain
            .as_ref()
            .is_some_and(|v| v.trim().is_empty() || v.len() > 256 || v.contains('\0'))
        {
            return Err(VaultError::InvalidInput);
        }
        if !["en-US", "en-GB"].contains(&self.locale.as_str()) {
            return Err(VaultError::InvalidInput);
        }
        for shortcut in [&self.dictation_shortcut, &self.cancel_shortcut]
            .into_iter()
            .chain(self.contextual_shortcut.iter())
            .chain(self.plain_shortcut.iter())
            .chain(self.prompt_shortcut.iter())
        {
            if shortcut.is_empty() || shortcut.len() > 128 || shortcut.contains('\0') {
                return Err(VaultError::InvalidInput);
            }
        }
        if self
            .input_device_id
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > 1024 || id.contains('\0'))
        {
            return Err(VaultError::InvalidInput);
        }
        if self
            .context_share_route
            .as_ref()
            .is_some_and(|key| key.is_empty() || key.len() > 4096 || key.contains('\0'))
        {
            return Err(VaultError::InvalidInput);
        }
        if self.meaning_model_id.as_ref().is_some_and(|id| {
            id.is_empty()
                || id.len() > 64
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        }) {
            return Err(VaultError::InvalidInput);
        }
        if ![1, 7, 30].contains(&self.history_days) || self.style_rules.len() > 100 {
            return Err(VaultError::InvalidInput);
        }
        let mut seen = std::collections::HashSet::new();
        for rule in &self.style_rules {
            crate::validate_id(&rule.id)?;
            if rule.body.is_empty()
                || rule.body.len() > 4096
                || rule.body.contains('\0')
                || !seen.insert(&rule.id)
            {
                return Err(VaultError::InvalidInput);
            }
        }
        self.validate_custom_roles()
    }
    fn validate_custom_roles(&self) -> VaultResult<()> {
        let mut ids = std::collections::HashSet::new();
        if self.custom_roles.len() > jargon_compose::MAX_CUSTOM_ROLES
            || !self
                .custom_roles
                .iter()
                .all(|role| role.is_valid() && ids.insert(role.id.as_str()))
        {
            return Err(VaultError::InvalidInput);
        }
        let selected = self.selected_custom_role();
        if selected.is_none()
            && (self.perspective == Perspective::Custom || self.custom_role_id.is_some())
        {
            return Err(VaultError::InvalidInput);
        }
        Ok(())
    }
    /// The saved custom role named by `custom_role_id`, if any.
    pub fn selected_custom_role(&self) -> Option<&jargon_compose::CustomRole> {
        let id = self.custom_role_id.as_deref()?;
        self.custom_roles.iter().find(|role| role.id == id)
    }
}
