//! Prompt-mode probe against a loopback llama-server the developer started by hand
//! from the bundled runtime and weights. Each utterance is built the way the app's
//! Prompt shortcut builds it (`composition_request::build_request` with the
//! session entry forcing Prompt intent), its level passed through the bundled
//! route's `route_level`, then prepared, dispatched and validated by the same
//! endpoint code the bundled route uses. Never starts a server.
//!
//!     cargo run -p jargon-bundled-rewrite --example prompt_probe -- \
//!         http://127.0.0.1:18431 qwen3-4b-instruct2507-q4km-v1 cases.txt \
//!         [low|medium|high] [auto|web_designer|...] [repeats] [expect-word] [as-selected]
//!
//! `cases.txt` holds one `label<TAB>utterance` per line; a line may end with a
//! third tab field naming the word that must appear (default: the expect-word
//! argument, or `skeleton`). Prints one tab-separated row per run.
use jargon_compose::*;
use jargon_local_endpoint::*;

/// Mirrors `src-tauri/src/composition_request.rs::build_request` for a Prompt
/// shortcut press with default style options and no mapping evidence.
fn request(
    connection: Connection,
    text: String,
    level: Level,
    perspective: Perspective,
) -> ComposeRequestV1 {
    let source = RuleRef {
        source: RuleSource::Session,
        id: "selected-session-style".into(),
        revision: 1,
    };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "prompt-probe".into(),
            revision_id: 1,
            generation: 1,
            attempt_id: uuid::Uuid::new_v4().to_string(),
        },
        policy: PolicyStamp {
            built_in_policy_version: POLICY_VERSION.into(),
            perspective_policy_version: PERSPECTIVE_POLICY_VERSION.into(),
            workspace_policy_digest: "personal".into(),
            consent_revision: 0,
        },
        request: Request {
            reply_task: None,
            original_revision_id: 1,
            baseline_revision_id: 1,
            text,
            intent: Intent::Prompt,
            intent_source: IntentSource::Session,
            exact_code_phrase: false,
            rewrite_expanded_prompt: false,
            clarification: None,
        },
        controls: Controls {
            mode: Mode::Jargonize,
            literal: false,
            mappings_enabled: true,
            level,
            perspective,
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

fn parse<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(serde_json::Value::String(
        value.into(),
    ))?)
}

struct Run {
    accepted: bool,
    text: String,
    seconds: f64,
    detail: String,
}

async fn run_once(
    service: &LocalEndpointService,
    text: &str,
    level: Level,
    perspective: Perspective,
) -> Result<Run, Box<dyn std::error::Error>> {
    let request = request(service.connection()?, text.into(), level, perspective);
    let (identity, policy) = (request.identity.clone(), request.policy.clone());
    let started = std::time::Instant::now();
    let LocalPreparation::Prepared(prepared) = service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await?
    else {
        return Err("unexpected bypass".into());
    };
    let packs = select_packs(text, perspective);
    let input_tokens = prepared.token_receipt().input_tokens;
    let response = service.dispatch(*prepared).await?;
    let seconds = started.elapsed().as_secs_f64();
    let raw = response.unvalidated_json().to_owned();
    let detail = format!("packs={packs:?} input_tokens={input_tokens}");
    Ok(
        match response.validate(&identity, &policy, &NoCapabilities) {
            Ok(v) => Run {
                accepted: v.final_text.is_some(),
                text: v
                    .final_text
                    .unwrap_or_else(|| format!("[{}] {raw}", v.receipt.outcome)),
                seconds,
                detail,
            },
            Err(error) => Run {
                accepted: false,
                text: format!("REJECTED {error}: {raw}"),
                seconds,
                detail,
            },
        },
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let arg = |n: usize| args.get(n).cloned();
    let origin = arg(1).ok_or("provide the loopback origin")?;
    let model = arg(2).ok_or("provide the model alias")?;
    let cases = std::fs::read_to_string(arg(3).ok_or("provide a cases file")?)?;
    let level: Level = parse(&arg(4).unwrap_or_else(|| "low".into()))?;
    let perspective: Perspective = parse(&arg(5).unwrap_or_else(|| "auto".into()))?;
    let repeats: usize = arg(6).unwrap_or_else(|| "1".into()).parse()?;
    let default_word = arg(7).unwrap_or_else(|| "skeleton".into());
    // `as-selected` skips the bundled route's level mapping, to measure a level directly.
    let as_selected = arg(8).as_deref() == Some("as-selected");
    let service = LocalEndpointService::new()?;
    service
        .connect(
            ConnectionProfile {
                profile_id: uuid::Uuid::new_v4().to_string(),
                revision: 1,
                origin,
                model,
                output_tokens: 1024,
                route_consent_reference: "explicit-bundled-selection:probe".into(),
                protocol: Protocol::LlamaCpp,
            },
            CancellationToken::new(),
        )
        .await?;
    for line in cases
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let mut fields = line.split('\t');
        let label = fields.next().unwrap_or_default();
        let text = fields.next().unwrap_or_default();
        let word = fields.next().unwrap_or(&default_word).to_lowercase();
        for _ in 0..repeats {
            let effective = if as_selected {
                level
            } else {
                jargon_bundled_rewrite::route_level(level)
            };
            let run = run_once(&service, text, effective, perspective).await?;
            let named = run.text.to_lowercase().contains(&word);
            println!(
                "{label}\t{level:?}->{effective:?}\t{perspective:?}\taccepted={}\tnames_{word}={named}\t{:.1}s\t{}\t{}",
                run.accepted,
                run.seconds,
                run.detail,
                run.text.replace('\n', " / ")
            );
        }
    }
    service.disconnect()?;
    Ok(())
}
