//! "Test connection": one tiny real Messages request with the user's own key and
//! the model Jargon will actually use, reported exactly as Anthropic answered. It
//! carries no user text, is only made on an explicit click, and never reports
//! success unless a well-formed message from the requested model came back.
use super::ModelCapabilities;
use crate::connection_test::{sanitize, NetFailure, PROMPT};
use crate::ConnectionTest;
use serde_json::{json, Value};

/// The test request: the production request's model and effort setting with a
/// fixed prompt and a 16-token cap.
pub(crate) fn test_body(model: &str, capabilities: ModelCapabilities) -> Vec<u8> {
    let mut value = json!({
        "model": model, "max_tokens": 16, "stream": false,
        "messages": [{"role": "user", "content": PROMPT}],
    });
    if capabilities.low_effort == Some(true) {
        value["output_config"] = json!({"effort": "low"});
    }
    serde_json::to_vec(&value).unwrap_or_default()
}

/// Anthropic's own error text from a JSON error body, bounded and with the key
/// (should it ever be echoed) removed.
fn provider_message(body: &[u8], key: &str) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    sanitize(value["error"]["message"].as_str()?, key)
}

fn status_hint(status: u16) -> &'static str {
    match status {
        400 => "The request was rejected as invalid.",
        401 => "The key was rejected.",
        402 => "The account has no credit for this request.",
        403 => "The key is not allowed to use this model.",
        404 => "The model was not found for this key.",
        429 => "Rate limited, or out of quota.",
        529 => "Anthropic is overloaded.",
        500..=599 => "Anthropic reported a problem on its side.",
        _ => "Anthropic did not accept the request.",
    }
}

/// Maps one finished request to what the user sees. Pure: tested with fixtures.
pub(crate) fn evaluate(
    model: &str,
    key: &str,
    outcome: Result<(u16, &[u8]), NetFailure>,
    latency_ms: u64,
) -> ConnectionTest {
    let report =
        |ok: bool, status: Option<u16>, reported: Option<String>, message: String| ConnectionTest {
            ok,
            provider: "Anthropic".into(),
            model: model.into(),
            reported_model: reported,
            latency_ms,
            http_status: status,
            message,
        };
    let (status, body) = match outcome {
        Ok(reply) => reply,
        Err(failure) => {
            let why = match failure {
                NetFailure::Timeout => "The request timed out.",
                NetFailure::Unreachable => "Could not reach Anthropic.",
                NetFailure::Redirected => {
                    "Anthropic redirected the request; Jargon does not follow redirects."
                }
            };
            return report(false, None, None, format!("Anthropic: {why}"));
        }
    };
    if !(200..300).contains(&status) {
        let said = provider_message(body, key)
            .map(|text| format!(" Anthropic said: {text}"))
            .unwrap_or_default();
        return report(
            false,
            Some(status),
            None,
            format!(
                "Anthropic returned HTTP {status}. {}{said}",
                status_hint(status)
            ),
        );
    }
    let value: Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => {
            return report(
                false,
                Some(status),
                None,
                format!("Anthropic answered HTTP {status} with a reply Jargon could not read."),
            )
        }
    };
    let reported = value["model"].as_str().map(str::to_owned);
    if value["type"] != "message" || value["role"] != "assistant" || reported.is_none() {
        return report(
            false,
            Some(status),
            reported,
            format!("Anthropic answered HTTP {status} but the reply was not a message."),
        );
    }
    // Every Claude model id is a pinned snapshot: the reply names exactly the request.
    if reported.as_deref() != Some(model) {
        let name = reported.clone().unwrap_or_default();
        return report(
            false,
            Some(status),
            reported,
            format!("Anthropic answered with {name} instead of {model}. Jargon would refuse that reply."),
        );
    }
    report(
        true,
        Some(status),
        reported,
        format!("Anthropic accepted {model} in {latency_ms} ms."),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(status: u16, body: Value) -> ConnectionTest {
        evaluate(
            "claude-sonnet-5-5",
            "sk-ant-secret",
            Ok((status, &serde_json::to_vec(&body).unwrap())),
            87,
        )
    }

    #[test]
    fn success_needs_a_message_from_exactly_the_requested_model() {
        let ok = run(
            200,
            json!({"type":"message","role":"assistant","model":"claude-sonnet-5-5","content":[],"stop_reason":"max_tokens"}),
        );
        assert!(ok.ok, "{ok:?}");
        assert_eq!(ok.latency_ms, 87);
        assert!(ok.message.contains("accepted claude-sonnet-5-5"));
        for body in [
            json!({"type":"message","role":"assistant","model":"claude-haiku-5-5"}),
            json!({"type":"message","role":"assistant"}),
            json!({"type":"error","error":{"message":"x"}}),
        ] {
            assert!(!run(200, body).ok);
        }
        assert!(!evaluate("m", "k", Ok((200, b"nope")), 1).ok);
    }

    #[test]
    fn errors_carry_status_and_anthropics_words_but_not_the_key() {
        let not_found = run(
            404,
            json!({"type":"error","error":{"type":"not_found_error","message":"model: claude-sonnet-5-5 (key sk-ant-secret)"}}),
        );
        assert!(!not_found.ok);
        assert_eq!(not_found.http_status, Some(404));
        assert!(not_found.message.contains("HTTP 404"));
        assert!(not_found.message.contains("The model was not found"));
        assert!(not_found.message.contains("model: claude-sonnet-5-5"));
        assert!(!not_found.message.contains("sk-ant-secret"));
        assert!(run(401, json!({"error":{"message":"invalid x-api-key"}}))
            .message
            .contains("The key was rejected."));
        assert!(run(429, json!({})).message.contains("Rate limited"));
        assert!(run(529, json!({})).message.contains("overloaded"));
    }

    #[test]
    fn the_test_request_names_the_model_and_sets_effort_only_where_the_list_reports_it() {
        let effort = ModelCapabilities {
            low_effort: Some(true),
            ..Default::default()
        };
        let body: Value = serde_json::from_slice(&test_body("claude-sonnet-5-5", effort)).unwrap();
        assert_eq!(body["model"], "claude-sonnet-5-5");
        assert_eq!(body["max_tokens"], 16);
        assert_eq!(body["output_config"]["effort"], "low");
        for unknown in [
            Default::default(),
            ModelCapabilities {
                low_effort: Some(false),
                ..Default::default()
            },
        ] {
            let old: Value =
                serde_json::from_slice(&test_body("claude-sonnet-5-5", unknown)).unwrap();
            assert!(old.get("output_config").is_none());
        }
    }
}
