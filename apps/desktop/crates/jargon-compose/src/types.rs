use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
macro_rules! enums {
    ($name:ident { $($v:ident),+ }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
        #[serde(rename_all="snake_case")]
        pub enum $name { $($v),+ }
    };
}
enums!(Mode { Dictate, Jargonize });
enums!(Intent {
    Prompt,
    FluentWriting
});
enums!(Level { Low, Medium, High });
enums!(Perspective {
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
    Custom
});
enums!(ResolvedPerspective {
    Neutral,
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
    Custom
});
enums!(Tone {
    Preserve,
    Neutral,
    Warm,
    Direct,
    Formal
});
enums!(Format {
    Preserve,
    Paragraphs,
    Bullets,
    Numbered
});
enums!(Length {
    Preserve,
    Concise,
    Expanded
});
enums!(CapabilityMode {
    Off,
    Suggest,
    AutoPrepare
});
enums!(ContextScope {
    Off,
    Selection,
    ActiveWindow
});
enums!(IntentSource {
    Session,
    SelectedProfile,
    PersonalDefault
});
enums!(RuleSource {
    Neutral,
    PersonalDefault,
    WorkspaceSuggestion,
    SelectedProfile,
    Session,
    SpokenTask
});
enums!(AdditionCategory {
    Method,
    Sequence,
    Tradeoff,
    SuccessCriterion
});
enums!(ChangeCategory {
    Spelling,
    Punctuation,
    Grammar,
    Terminology,
    Structure,
    Style,
    SuggestedApproach
});
enums!(UnchangedReason {
    AlreadyClear,
    InsufficientSupport,
    LiteralPreserved
});
enums!(UnavailableReason {
    UnsupportedRequest,
    InsufficientContext
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub schema_version: u8,
    pub session_id: String,
    pub revision_id: u32,
    pub generation: u32,
    pub attempt_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct PolicyStamp {
    pub built_in_policy_version: String,
    pub perspective_policy_version: String,
    pub workspace_policy_digest: String,
    pub consent_revision: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_task: Option<crate::ReplyTaskData>,
    pub original_revision_id: u32,
    pub baseline_revision_id: u32,
    pub text: String,
    pub intent: Intent,
    pub intent_source: IntentSource,
    pub exact_code_phrase: bool,
    pub rewrite_expanded_prompt: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clarification: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub mode: Mode,
    pub literal: bool,
    pub mappings_enabled: bool,
    pub level: Level,
    pub perspective: Perspective,
    pub capability_mode: CapabilityMode,
    pub context_scope: ContextScope,
    /// Present exactly when `perspective` is `Custom`: the user's own saved role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_role: Option<CustomRole>,
}
/// A user-authored Prompt-mode role. The brief is the user's own setting and is
/// framed beneath the built-in policy; it cannot replace that policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CustomRole {
    pub id: String,
    pub name: String,
    pub prompt: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct RuleRef {
    pub source: RuleSource,
    pub id: String,
    pub revision: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct EffectiveStyle {
    pub tone: Tone,
    pub format: Format,
    pub length: Length,
    pub locale: String,
    pub tone_source: RuleRef,
    pub format_source: RuleRef,
    pub length_source: RuleRef,
    pub locale_source: RuleRef,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct MappingRef {
    pub mapping_id: String,
    pub version: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub reference: MappingRef,
    pub definition: String,
    pub examples: Vec<String>,
    pub counterexamples: Vec<String>,
    pub domain: String,
    pub provenance: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ProtectedSpan {
    pub reference: MappingRef,
    pub original_start: u32,
    pub original_end: u32,
    pub baseline_start: u32,
    pub baseline_end: u32,
    pub exact_expansion: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub id: String,
    pub method: String,
    pub source_identity: String,
    pub consent_revision: u32,
    pub age_ms: u32,
    pub bounds: String,
    pub truncated: bool,
    pub text: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub id: String,
    pub description: String,
    pub parameter_schema: String,
    pub availability: String,
    pub destination_binding: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub connection_profile_id: String,
    pub model_profile_revision: u32,
    pub tokenizer_revision: String,
    pub approved_origin: String,
    pub credential_reference: Option<String>,
    pub route_consent_reference: String,
    pub context_tokens: u32,
    pub output_tokens: u32,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ComposeRequestV1 {
    pub identity: Identity,
    pub policy: PolicyStamp,
    pub request: Request,
    pub controls: Controls,
    pub effective_style: EffectiveStyle,
    pub definitions: Vec<Definition>,
    pub protected_spans: Vec<ProtectedSpan>,
    pub evidence: Vec<Evidence>,
    pub capabilities: Vec<Capability>,
    pub connection: Connection,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Addition {
    pub id: String,
    pub category: AdditionCategory,
    pub text: String,
    pub occurrence: u32,
    pub rationale: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CapabilitySuggestion {
    pub capability_id: String,
    pub reason: String,
    pub arguments_json: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub interpretation: String,
    pub evidence_refs: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ModelResultV1 {
    Proposed {
        text: String,
        change_categories: Vec<ChangeCategory>,
        applied_mapping_refs: Vec<MappingRef>,
        used_context_ids: Vec<String>,
        resolved_perspective: ResolvedPerspective,
        additions: Vec<Addition>,
        assumptions: Vec<String>,
        warnings: Vec<String>,
        capability_suggestions: Vec<CapabilitySuggestion>,
    },
    Unchanged {
        reason_code: UnchangedReason,
        resolved_perspective: ResolvedPerspective,
    },
    NeedsChoice {
        question: String,
        choices: Vec<Choice>,
    },
    Unavailable {
        reason_code: UnavailableReason,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ReviewReceipt {
    pub outcome: String,
    pub selected_mapping_refs: Vec<MappingRef>,
    pub selected_context_ids: Vec<String>,
    pub identity: Identity,
    pub policy: PolicyStamp,
    pub level: Level,
    pub selected_perspective: Perspective,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_role_name: Option<String>,
    pub resolved_perspective: Option<ResolvedPerspective>,
    pub intent: Intent,
    pub style: EffectiveStyle,
    pub connection_profile_id: String,
    pub model_profile_revision: u32,
    pub material_flags: Vec<String>,
    pub requires_review: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct AdditionSpan {
    pub addition_id: String,
    pub start_utf8: u32,
    pub end_utf8: u32,
}
