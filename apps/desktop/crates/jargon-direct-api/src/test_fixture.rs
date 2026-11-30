use jargon_compose::*;
pub fn request(connection: Connection, text: String) -> ComposeRequestV1 {
    let source = RuleRef {
        source: RuleSource::Neutral,
        id: "fixture-default".into(),
        revision: 1,
    };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "local-loopback-fixture".into(),
            revision_id: 1,
            generation: 1,
            attempt_id: uuid::Uuid::new_v4().to_string(),
        },
        policy: PolicyStamp {
            built_in_policy_version: POLICY_VERSION.into(),
            perspective_policy_version: jargon_compose::PERSPECTIVE_POLICY_VERSION.into(),
            workspace_policy_digest: "personal".into(),
            consent_revision: 1,
        },
        request: Request {
            reply_task: None,
            original_revision_id: 1,
            baseline_revision_id: 1,
            text,
            clarification: None,
            intent: Intent::FluentWriting,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
        },
        controls: Controls {
            mode: Mode::Jargonize,
            literal: false,
            mappings_enabled: true,
            level: Level::Low,
            perspective: Perspective::Auto,
            capability_mode: CapabilityMode::Off,
            context_scope: ContextScope::Off,
            custom_role: None,
        },
        effective_style: EffectiveStyle {
            tone: Tone::Preserve,
            format: Format::Preserve,
            length: Length::Preserve,
            locale: "en-US".into(),
            tone_source: source.clone(),
            format_source: source.clone(),
            length_source: source.clone(),
            locale_source: source,
        },
        definitions: vec![],
        protected_spans: vec![],
        evidence: vec![],
        capabilities: vec![],
        connection,
    }
}
