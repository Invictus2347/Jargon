//! Explicit synthetic local-model evaluation. No remote credential or provider route exists.
use jargon_compose::*;
use jargon_local_endpoint::*;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
#[path = "../../../crates/jargon-bundled-rewrite/examples/support/mod.rs"]
mod support;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    job_id: String,
    case_id: String,
    arm: String,
    level: Level,
    perspective: Perspective,
    text: String,
    source: Option<String>,
    source_age_ms: u32,
    definitions: Vec<String>,
}
fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
async fn generic(
    origin: &str,
    model: &str,
    job: &Job,
    cancel: CancellationToken,
) -> Result<(String, String), String> {
    let template = include_str!("../generic-prompt.txt");
    let user = serde_json::json!({"user_instruction":job.text,"source_evidence":job.source});
    let body = serde_json::to_vec(&serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": template},
            {"role": "user", "content": user.to_string()},
        ],
        "temperature": 0,
        "max_tokens": 1024,
    }))
    .map_err(|_| "generic serialization")?;
    if body.len() > 64 * 1024 {
        return Err("generic budget exceeded".into());
    }
    let body_hash = hash(&body);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "generic client")?;
    let operation = async {
        let mut response = client
            .post(format!("{origin}/v1/chat/completions"))
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .await
            .map_err(|_| "generic transport")?;
        if !response.status().is_success() {
            return Err("generic response rejected");
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "generic response read")?
        {
            if bytes.len() + chunk.len() > 64 * 1024 {
                return Err("generic response bound");
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| "generic response malformed")?;
        let text = value
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .filter(|s| s.len() <= 16 * 1024)
            .ok_or("generic text missing")?;
        Ok((text.to_string(), body_hash))
    };
    tokio::pin!(operation);
    loop {
        tokio::select! {
            result = &mut operation => return result.map_err(String::from),
            _ = tokio::time::sleep(Duration::from_millis(25)) => {
                if cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
            }
        }
    }
}
fn write_outputs(
    path: &Path,
    outputs: &[serde_json::Value],
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = path.with_extension("pending");
    fs::write(&temp, serde_json::to_vec_pretty(outputs)?)?;
    fs::rename(temp, path)?;
    Ok(())
}
/// The compose request for one Jargon arm: the job's text, plus its source as selection
/// evidence and its definitions as mappings unless the arm withholds them.
fn jargon_request(connection: Connection, job: &Job) -> ComposeRequestV1 {
    let mut request = support::request(connection, job.text.clone());
    request.controls.level = job.level;
    request.controls.perspective = job.perspective;
    if job.arm != "jargon_no_context" {
        if let Some(source) = &job.source {
            request.controls.context_scope = ContextScope::Selection;
            request.evidence.push(Evidence {
                id: "synthetic-source-1".into(),
                method: "selection_ax".into(),
                source_identity: "synthetic-evaluation-source".into(),
                consent_revision: 1,
                age_ms: job.source_age_ms,
                bounds: "explicit synthetic full source".into(),
                truncated: false,
                text: source.clone(),
            });
        }
    }
    if job.arm != "jargon_no_mappings" {
        for (index, definition) in job.definitions.iter().enumerate() {
            request.definitions.push(Definition {
                reference: MappingRef {
                    mapping_id: format!("synthetic-definition-{index}"),
                    version: 1,
                },
                definition: definition.clone(),
                examples: vec![],
                counterexamples: vec![],
                domain: "synthetic-evaluation".into(),
                provenance: "authored fixture; not company authorization".into(),
            });
        }
    } else {
        request.controls.mappings_enabled = false;
    }
    request
}
/// Prepares, dispatches and validates one request, recording digests of exactly what the
/// local route sends and the outcome in `row`.
async fn run_jargon(
    service: &LocalEndpointService,
    request: ComposeRequestV1,
    cancel: CancellationToken,
    row: &mut serde_json::Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let identity = request.identity.clone();
    let policy = request.policy.clone();
    row["request_sha256"] = hash(&serde_json::to_vec(&request)?).into();
    match service.prepare(request, &identity, &policy, cancel).await {
        Ok(LocalPreparation::Prepared(prepared)) => {
            let compiled = prepared.compiled();
            row["compiler_policy_sha256"] = hash(compiled.policy().as_bytes()).into();
            row["compiled_payload_sha256"] = hash(compiled.payload().as_bytes()).into();
            // Local routes send the proposal-only form of the compiled schema.
            row["result_schema_sha256"] = proposal_schema(compiled.result_schema())
                .map(|schema| hash(schema.as_bytes()))
                .into();
            row["token_receipt"] = serde_json::to_value(prepared.token_receipt())?;
            match service.dispatch(*prepared).await {
                Ok(response) => match response.validate(&identity, &policy, &NoCapabilities) {
                    Ok(validated) => {
                        row["status"] = "validated".into();
                        row["display_kind"] = if validated.final_text.is_some() {
                            "final_text"
                        } else {
                            "structured_model_result"
                        }
                        .into();
                        row["text"] = validated
                            .final_text
                            .unwrap_or_else(|| {
                                serde_json::to_string(&validated.result).unwrap_or_default()
                            })
                            .into();
                        row["result"] = serde_json::to_value(validated.result)?;
                        row["receipt"] = serde_json::to_value(validated.receipt)?;
                        row["choices"] = serde_json::to_value(validated.choices)?;
                    }
                    Err(error) => {
                        row["status"] = "validation_rejected".into();
                        row["error"] = error.to_string().into();
                    }
                },
                Err(error) => {
                    row["status"] = "error".into();
                    row["error"] = error.to_string().into();
                }
            }
        }
        Ok(LocalPreparation::Bypass { text, reason }) => {
            row["status"] = "deterministic_bypass".into();
            row["text"] = text.into();
            row["reason"] = reason.into();
        }
        Err(error) => {
            row["status"] = "prepare_rejected".into();
            row["error"] = error.to_string().into();
        }
    }
    Ok(())
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 5 {
        return Err("usage: runner LOOPBACK_ORIGIN MODEL_ALIAS JOBS_JSON OUTPUTS_JSON".into());
    }
    let input = fs::read(&args[3])?;
    if input.len() > 8 * 1024 * 1024 {
        return Err("job file exceeds bound".into());
    }
    let jobs: Vec<Job> = serde_json::from_slice(&input)?;
    if jobs.is_empty() || jobs.len() > 100 {
        return Err("bounded run requires1..100 jobs".into());
    }
    let output = Path::new(&args[4]);
    if output.exists() {
        return Err("refusing to overwrite outputs".into());
    }
    let profile = ConnectionProfile {
        profile_id: uuid::Uuid::new_v4().to_string(),
        revision: 1,
        origin: args[1].clone(),
        model: args[2].clone(),
        output_tokens: 1024,
        route_consent_reference: "explicit-local-synthetic-evaluation".into(),
        protocol: Default::default(),
    }
    .validate()?;
    let service = LocalEndpointService::new()?;
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        signal.cancel();
    });
    let initial_probe = service
        .connect(profile.clone(), cancel.clone())
        .await?
        .probe;
    let initial = service.connection()?;
    let origin = initial.approved_origin.clone();
    let mut outputs = vec![];
    for job in jobs {
        if cancel.is_cancelled() {
            break;
        }
        let begin = Instant::now();
        let common = serde_json::json!({"job_id":job.job_id,"case_id":job.case_id,"arm":job.arm,"level":job.level,"perspective":job.perspective,"connection":initial});
        let mut row = common;
        row["probe"] = serde_json::to_value(&initial_probe)?;
        if service
            .connect(profile.clone(), cancel.clone())
            .await?
            .probe
            != initial_probe
        {
            return Err("model identity changed before evaluation job".into());
        }
        if job.arm == "synthetic_transcript" {
            row["status"] = "synthetic_transcript".into();
            row["text"] = job.text.clone().into();
            row["audio_asr_evidence"] = "UNKNOWN; authored transcript baseline only".into();
        } else if job.arm == "minimal_generic" {
            match generic(&origin, &profile.model, &job, cancel.clone()).await {
                Ok((text, digest)) => {
                    row["status"] = "generated_baseline".into();
                    row["text"] = text.into();
                    row["wire_sha256"] = digest.into();
                }
                Err(error) => {
                    row["status"] = "error".into();
                    row["error"] = error.into();
                }
            }
        } else if ["jargon", "jargon_no_context", "jargon_no_mappings"].contains(&job.arm.as_str())
        {
            let request = jargon_request(service.connection()?, &job);
            run_jargon(&service, request, cancel.clone(), &mut row).await?;
        } else {
            return Err("unknown comparison arm".into());
        }
        if job.arm != "synthetic_transcript" && !cancel.is_cancelled() {
            match service.connect(profile.clone(), cancel.clone()).await {
                Ok(snapshot) if snapshot.probe == initial_probe => {}
                _ => {
                    row["status"] = "model_binding_unverified".into();
                    if let Some(fields) = row.as_object_mut() {
                        fields.remove("text");
                    }
                }
            }
        }
        row["processing_ms"] = (begin.elapsed().as_millis() as u64).into();
        outputs.push(row);
        write_outputs(output, &outputs)?;
    }
    service.disconnect()?;
    if cancel.is_cancelled() {
        return Err(
            "evaluation cancelled; completed outputs retained, remaining jobs unknown".into(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_origins_are_rejected_before_any_transport() {
        for origin in [
            "https://api.example.com",
            "http://192.168.1.2:8080",
            "http://127.0.0.1:8080/private",
            "http://user:secret@127.0.0.1:8080",
        ] {
            let profile = ConnectionProfile {
                profile_id: "fixture".into(),
                revision: 1,
                origin: origin.into(),
                model: "fixture".into(),
                output_tokens: 1024,
                route_consent_reference: "fixture".into(),
                protocol: Default::default(),
            };
            assert!(profile.validate().is_err());
        }
    }
    #[test]
    fn jobs_reject_unknown_settings_and_extra_authority() {
        let job = serde_json::json!({"job_id":"fixture","case_id":"fixture","arm":"jargon","level":"unlimited","perspective":"auto","text":"fixture","source":null,"source_age_ms":0,"definitions":[]});
        assert!(serde_json::from_value::<Job>(job.clone()).is_err());
        let mut changed = job;
        changed["level"] = "low".into();
        changed["credential"] = "secret".into();
        assert!(serde_json::from_value::<Job>(changed).is_err());
    }
}
