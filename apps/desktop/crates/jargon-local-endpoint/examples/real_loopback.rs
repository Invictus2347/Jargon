//! Explicit synthetic fixture against a user-selected loopback server. No automatic server startup.
use jargon_compose::*;
use jargon_local_endpoint::*;
fn request(connection: Connection, text: String) -> ComposeRequestV1 {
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
            intent: Intent::FluentWriting,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
            clarification: None,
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
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let origin = std::env::args()
        .nth(1)
        .ok_or("provide explicit loopback origin")?;
    let model = std::env::args()
        .nth(2)
        .ok_or("provide explicit model alias")?;
    let service = LocalEndpointService::new()?;
    let profile = ConnectionProfile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
        origin,
        model,
        output_tokens: 1024,
        route_consent_reference: "explicit-synthetic-fixture".into(),
        protocol: Default::default(),
    };
    let connected = service.connect(profile, CancellationToken::new()).await?;
    let text = std::env::args()
        .nth(3)
        .unwrap_or_else(|| "Please keep the bottm bar visible.".into());
    let request = request(service.connection()?, text);
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    let start = std::time::Instant::now();
    let LocalPreparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await?
    else {
        return Err("unexpected bypass".into());
    };
    let preparation_ms = start.elapsed().as_millis();
    let response = service.dispatch(*prepared).await?;
    let tokens = response.tokens.clone();
    let raw = response.unvalidated_json().to_string();
    let validated = match response.validate(&identity, &policy, &NoCapabilities) {
        Ok(value) => value,
        Err(error) => {
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"scope":"rejected synthetic fixture only","tokens":tokens,"unvalidatedJson":raw,"error":error.to_string()})
                )?
            );
            return Err(error.into());
        }
    };
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"schemaVersion":1,"scope":"synthetic real loopback model; semantic quality experimental","connection":connected,"tokens":tokens,"preparationMs":preparation_ms,"totalMs":start.elapsed().as_millis(),"result":validated.result,"finalText":validated.final_text,"receipt":validated.receipt,"choices":validated.choices})
        )?
    );
    service.disconnect()?;
    Ok(())
}
