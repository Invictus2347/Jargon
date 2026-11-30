//! Loads an installed on-device model the way the app does and runs one Prompt
//! rewrite through it: select, load (supervised worker, sandbox, unix socket),
//! prepare, dispatch, validate, unload. Prints each step's result so a failing
//! step names its own error. Quit Jargon first: the model folder is locked by
//! the running app.
//!
//!     cargo run -p jargon-bundled-rewrite --example load_probe -- \
//!         "<model root>" "<Jargon.app/Contents/MacOS/jargon-desktop>" <model id> "<utterance>"
use jargon_bundled_rewrite::{
    BundledRewriteService, CancellationToken, LocalPreparation, SharedInferenceGate,
};
use jargon_compose::*;

fn request(connection: Connection, text: String) -> ComposeRequestV1 {
    let source = RuleRef {
        source: RuleSource::Session,
        id: "selected-session-style".into(),
        revision: 1,
    };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "load-probe".into(),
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
            level: Level::High,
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
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let arg = |n: usize, what: &str| args.get(n).cloned().ok_or(format!("provide {what}"));
    let (root, worker, model, text) = (
        arg(1, "the model root")?,
        arg(2, "the worker executable")?,
        arg(3, "the model id")?,
        arg(4, "an utterance")?,
    );
    let service =
        BundledRewriteService::with_worker_executable(&root, &worker, SharedInferenceGate::new())?;
    println!("open: ok");
    println!("select: {:?}", service.select(&model));
    let started = std::time::Instant::now();
    let loaded = service.load(CancellationToken::new()).await;
    println!(
        "load: {:?} in {:.1}s",
        loaded.as_ref().map(|s| s.loaded_model_id.clone()),
        started.elapsed().as_secs_f64()
    );
    if loaded.is_err() {
        println!("resources: {:?}", service.snapshot().map(|s| s.resources));
        return Ok(());
    }
    let request = request(service.connection()?, text);
    let (identity, policy) = (request.identity.clone(), request.policy.clone());
    let started = std::time::Instant::now();
    match service
        .prepare(request, &identity, &policy, CancellationToken::new())
        .await
    {
        Ok(LocalPreparation::Prepared(prepared)) => match service.dispatch(*prepared).await {
            Ok(response) => {
                let raw = response.unvalidated_json().to_owned();
                match response.validate(&identity, &policy, &NoCapabilities) {
                    Ok(v) => println!(
                        "rewrite: accepted in {:.1}s: {:?}",
                        started.elapsed().as_secs_f64(),
                        v.final_text
                    ),
                    Err(error) => println!("rewrite: REJECTED {error}: {raw}"),
                }
            }
            Err(error) => println!("dispatch: {error:?}"),
        },
        Ok(_) => println!("prepare: bypass"),
        Err(error) => println!("prepare: {error:?}"),
    }
    println!("unload: {:?}", service.unload());
    Ok(())
}
