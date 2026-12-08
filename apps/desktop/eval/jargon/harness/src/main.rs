//! Jargonize eval harness. Compiles each case with the production jargon-compose of whichever
//! apps/desktop checkout this crate was staged against, sends it through the production
//! LocalEndpointService to a loopback llama-server and records the validated result per case.
//! Mirrors eval/runner; no remote route, no credentials, loopback origins only.
use jargon_compose::*;
use jargon_local_endpoint::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Instant};

#[derive(Deserialize)]
struct Cases {
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    id: String,
    input: String,
    level: Level,
    perspective: String,
}
fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}
/// A Prompt-intent request shaped like the app's session request (neutral style, mappings on,
/// no context, no capabilities), as in eval/runner's support::request.
fn request(connection: Connection, text: String, level: Level, perspective: Perspective) -> ComposeRequestV1 {
    let source = RuleRef { source: RuleSource::Neutral, id: "fixture-default".into(), revision: 1 };
    ComposeRequestV1 {
        identity: Identity {
            schema_version: 1,
            session_id: "jargonize-eval".into(),
            revision_id: 1,
            generation: 1,
            attempt_id: uuid::Uuid::new_v4().to_string(),
        },
        policy: PolicyStamp {
            built_in_policy_version: POLICY_VERSION.into(),
            perspective_policy_version: PERSPECTIVE_POLICY_VERSION.into(),
            workspace_policy_digest: "personal".into(),
            consent_revision: 1,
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
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<_> = std::env::args().collect();
    if a.len() != 5 {
        return Err("usage: harness LOOPBACK_ORIGIN MODEL_ALIAS CASES_JSON OUT_DIR".into());
    }
    let cases: Cases = serde_json::from_slice(&fs::read(&a[3])?)?;
    let out = Path::new(&a[4]);
    if out.join("results.json").exists() {
        return Err("refusing to overwrite results.json".into());
    }
    fs::create_dir_all(out.join("raw"))?;
    let profile = ConnectionProfile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
        origin: a[1].clone(),
        model: a[2].clone(),
        output_tokens: 1024,
        route_consent_reference: "explicit-local-synthetic-evaluation".into(),
        protocol: Default::default(),
    }
    .validate()?;
    // MEANING_MODEL=dir (holding tokenizer.json and model.safetensors) with MEANING_HEAD=file (its
    // trained classifier, from crates/jargon-bundled-rewrite/src/meaning_heads) turns on
    // meaning-based cue matching for this run, exactly as the app does once a model is selected.
    let meaning_id = match std::env::var_os("MEANING_MODEL") {
        Some(dir) => {
            let dir = Path::new(&dir);
            let head = std::env::var_os("MEANING_HEAD").ok_or("MEANING_MODEL needs MEANING_HEAD")?;
            let model = jargon_compose::meaning::StaticModel::from_files(
                &fs::read(dir.join("tokenizer.json"))?,
                &fs::read(dir.join("model.safetensors"))?,
            )?;
            let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let index = jargon_compose::meaning::MeaningIndex::new(id.clone(), model, &fs::read(head)?)?;
            jargon_compose::meaning::install(std::sync::Arc::new(index));
            Some(id)
        }
        None => None,
    };
    let service = LocalEndpointService::new()?;
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        signal.cancel();
    });
    let probe = service.connect(profile, cancel.clone()).await?.probe;
    let mut rows = vec![];
    for case in cases.cases {
        if cancel.is_cancelled() {
            break;
        }
        let begin = Instant::now();
        // A perspective id this checkout does not know is recorded, not fatal: newer cases can be
        // run against an older build and simply show up as unsupported.
        let perspective: Perspective = match serde_json::from_value(serde_json::Value::String(case.perspective.clone())) {
            Ok(p) => p,
            Err(_) => {
                eprintln!("{} perspective_unsupported ({})", case.id, case.perspective);
                rows.push(serde_json::json!({
                    "case_id": case.id, "input": case.input, "level": case.level, "perspective": case.perspective,
                    "status": "perspective_unsupported",
                    "error": format!("perspective `{}` is not known to this build", case.perspective),
                }));
                continue;
            }
        };
        let req = request(service.connection()?, case.input.clone(), case.level, perspective);
        let identity = req.identity.clone();
        let policy = req.policy.clone();
        let mut row = serde_json::json!({
            "case_id": case.id, "input": case.input, "level": case.level, "perspective": perspective,
            "policy_version": policy.built_in_policy_version,
            "perspective_policy_version": policy.perspective_policy_version,
            "probe": probe,
            "meaning_model": meaning_id,
            "cues": select_cues(&case.input, perspective).iter().map(|c| c.term.clone()).collect::<Vec<_>>(),
        });
        let mut raw = serde_json::json!({});
        match service.prepare(req, &identity, &policy, cancel.clone()).await {
            Ok(LocalPreparation::Prepared(prepared)) => {
                let c = prepared.compiled();
                row["system_sha256"] = hash(c.policy().as_bytes()).into();
                row["system_chars"] = c.policy().len().into();
                row["payload_sha256"] = hash(c.payload().as_bytes()).into();
                row["token_receipt"] = serde_json::to_value(prepared.token_receipt())?;
                raw["system"] = c.policy().into();
                raw["payload"] = c.payload().into();
                match service.dispatch(*prepared).await {
                    Ok(response) => {
                        let unvalidated = response.unvalidated_json().to_string();
                        row["raw_json"] = unvalidated.clone().into();
                        if let Some(t) = serde_json::from_str::<serde_json::Value>(&unvalidated)
                            .ok()
                            .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(String::from))
                        {
                            row["unvalidated_text"] = t.into();
                        }
                        match response.validate(&identity, &policy, &NoCapabilities) {
                        Ok(v) => {
                            row["status"] = "validated".into();
                            row["outcome"] = v.receipt.outcome.clone().into();
                            row["text"] = v
                                .final_text
                                .clone()
                                .unwrap_or_else(|| serde_json::to_string(&v.result).unwrap_or_default())
                                .into();
                            row["result"] = serde_json::to_value(&v.result)?;
                            row["choices"] = serde_json::to_value(&v.choices)?;
                        }
                        Err(e) => {
                            row["status"] = "validation_rejected".into();
                            row["error"] = e.to_string().into();
                        }
                        }
                    }
                    Err(e) => {
                        row["status"] = "error".into();
                        row["error"] = e.to_string().into();
                    }
                }
            }
            Ok(LocalPreparation::Bypass { text, reason }) => {
                row["status"] = "deterministic_bypass".into();
                row["text"] = text.into();
                row["reason"] = reason.into();
            }
            Err(e) => {
                row["status"] = "prepare_rejected".into();
                row["error"] = e.to_string().into();
            }
        }
        row["processing_ms"] = (begin.elapsed().as_millis() as u64).into();
        eprintln!("{} {} {}ms", case.id, row["status"], row["processing_ms"]);
        fs::write(out.join("raw").join(format!("{}.json", case.id)), serde_json::to_vec_pretty(&raw)?)?;
        rows.push(row);
    }
    service.disconnect()?;
    if cancel.is_cancelled() {
        fs::write(out.join("results.partial.json"), serde_json::to_vec_pretty(&rows)?)?;
        return Err("cancelled; partial results in results.partial.json".into());
    }
    fs::write(out.join("results.json"), serde_json::to_vec_pretty(&rows)?)?;
    Ok(())
}
