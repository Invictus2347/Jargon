//! "Test connection": one tiny real request with the user's own key and the model
//! Jargon will actually use, reported exactly as the provider answered. It carries
//! no user text (a fixed prompt), is only ever made on an explicit click, and never
//! reports success unless a well-formed reply from the requested model came back.
//! This module holds the report every route returns, the helpers that keep the key out of
//! it, and the OpenAI and OpenRouter request; Anthropic's is in `anthropic::connection_test`.
use crate::native_protocol::OpenAi;
use crate::Protocol;
use serde::Serialize;
use serde_json::{json, Value};

pub(crate) const PROMPT: &str = "Reply with the single word OK.";
/// Longest provider message shown. Provider error text is data, never markup.
const MAX_MESSAGE: usize = 300;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTest {
    /// True only for a 2xx reply with the expected shape from the requested model.
    pub ok: bool,
    pub provider: String,
    /// The model Jargon asked for (the one rewrites use).
    pub model: String,
    /// The model name the provider's reply carried, when it had one.
    pub reported_model: Option<String>,
    pub latency_ms: u64,
    /// The HTTP status, or none when no reply arrived.
    pub http_status: Option<u16>,
    /// Plain text for the user: the outcome and, on failure, the provider's own words.
    pub message: String,
}

/// How a request ended without an HTTP reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetFailure {
    Timeout,
    Unreachable,
    Redirected,
}

impl OpenAi {
    fn provider_name(self) -> &'static str {
        match self {
            Self::Direct => "OpenAI",
            Self::OpenRouter => "OpenRouter",
        }
    }
}

/// The request body of the test: the production request's model, reasoning
/// setting and (for OpenRouter) provider pinning, with a fixed prompt and a
/// 16-token cap.
pub(crate) fn test_body(protocol: OpenAi) -> Vec<u8> {
    let value = match protocol {
        OpenAi::Direct => json!({
            "model": crate::MODEL, "store": false, "stream": false,
            "max_output_tokens": 16, "reasoning": {"effort": "none"},
            "input": PROMPT,
        }),
        OpenAi::OpenRouter => json!({
            "model": crate::OPENROUTER_MODEL, "stream": false, "max_tokens": 16,
            "reasoning": {"effort": "none"},
            "messages": [{"role": "user", "content": PROMPT}],
            "provider": {"only": ["openai"], "order": ["openai"], "allow_fallbacks": false,
                "require_parameters": true, "data_collection": "deny"},
            "plugins": [], "transforms": [],
        }),
    };
    serde_json::to_vec(&value).unwrap_or_default()
}

/// The provider's own error text from a JSON error body, bounded and with the
/// key (should a provider ever echo it) removed.
pub(crate) fn provider_message(body: &[u8], key: &str) -> Option<String> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let error = &value["error"];
    sanitize(
        error["message"]
            .as_str()
            .or_else(|| error.as_str())
            .or_else(|| value["message"].as_str())?,
        key,
    )
}
/// Provider text as shown to the user: without the key, control characters or excess length.
pub(crate) fn sanitize(text: &str, key: &str) -> Option<String> {
    let mut text = text.to_owned();
    if !key.is_empty() {
        text = text.replace(key, "[key]");
    }
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_MESSAGE)
        .collect();
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// True when the provider's machine-readable error code names a missing model.
fn model_not_found(body: &[u8]) -> bool {
    serde_json::from_slice::<Value>(body)
        .is_ok_and(|value| value["error"]["code"].as_str() == Some("model_not_found"))
}

/// A short reading of an HTTP status, so a bare code is never the whole message.
pub(crate) fn status_hint(status: u16) -> &'static str {
    match status {
        400 => "The request was rejected as invalid.",
        401 => "The key was rejected.",
        402 => "The account has no credit for this request.",
        403 => "The key is not allowed to use this model.",
        404 => "The model was not found for this key.",
        413 => "The request was too large.",
        429 => "Rate limited, or out of quota.",
        529 => "The provider is overloaded.",
        500..=599 => "The provider reported a problem on its side.",
        _ => "The provider did not accept the request.",
    }
}

/// Maps one finished request to what the user sees. Pure: tested with fixtures.
pub(crate) fn evaluate(
    protocol: OpenAi,
    key: &str,
    outcome: Result<(u16, &[u8]), NetFailure>,
    latency_ms: u64,
) -> ConnectionTest {
    let provider = protocol.provider_name();
    let model = protocol.model(&());
    let report =
        |ok: bool, status: Option<u16>, reported: Option<String>, message: String| ConnectionTest {
            ok,
            provider: provider.into(),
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
                NetFailure::Unreachable => "Could not reach the provider.",
                NetFailure::Redirected => {
                    "The provider redirected the request; Jargon does not follow redirects."
                }
            };
            return report(false, None, None, format!("{provider}: {why}"));
        }
    };
    if !(200..300).contains(&status) {
        let said = provider_message(body, key)
            .map(|text| format!(" {provider} said: {text}"))
            .unwrap_or_default();
        // OpenAI reports an unknown model as `model_not_found` (with a 400 or a
        // 404 depending on the endpoint); OpenRouter as a 404. Either way the
        // user must learn the model id itself is the problem, not the key.
        let hint = if status == 404 || model_not_found(body) {
            format!("Model not found: {provider} does not offer {model} to this key, and Jargon uses only that model on this route.")
        } else {
            status_hint(status).to_owned()
        };
        return report(
            false,
            Some(status),
            None,
            format!("{provider} returned HTTP {status}. {hint}{said}"),
        );
    }
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return report(
            false,
            Some(status),
            None,
            format!("{provider} answered HTTP {status} with a reply Jargon could not read."),
        );
    };
    let reported = value["model"].as_str().map(str::to_owned);
    let shaped = match protocol {
        OpenAi::Direct => value["output"].is_array(),
        OpenAi::OpenRouter => value["choices"].as_array().is_some_and(|c| !c.is_empty()),
    };
    if !shaped || reported.is_none() {
        return report(
            false,
            Some(status),
            reported,
            format!(
                "{provider} answered HTTP {status} but the reply did not look like a completion."
            ),
        );
    }
    if !reported
        .as_deref()
        .is_some_and(|name| crate::model_matches(model, name))
    {
        let name = reported.clone().unwrap_or_default();
        return report(
            false,
            Some(status),
            reported,
            format!(
                "{provider} answered with {name} instead of {model}. Jargon would refuse that reply."
            ),
        );
    }
    if matches!(protocol, OpenAi::OpenRouter) {
        if !value["error"].is_null() {
            let said = provider_message(body, key).unwrap_or_default();
            return report(
                false,
                Some(status),
                reported,
                format!("OpenRouter reported an error in an HTTP {status} reply. {said}"),
            );
        }
        match value["provider"].as_str() {
            Some("OpenAI") => {}
            Some(other) => {
                return report(
                    false,
                    Some(status),
                    reported,
                    format!("OpenRouter routed the request to {other}, not OpenAI. Jargon would refuse that reply."),
                )
            }
            None => {
                return report(
                    false,
                    Some(status),
                    reported,
                    "OpenRouter did not say which provider answered. Jargon would refuse that reply."
                        .into(),
                )
            }
        }
    }
    let detail = match reported.as_deref() {
        Some(name) if name != model => format!(" It reports {name}."),
        _ => String::new(),
    };
    report(
        true,
        Some(status),
        reported,
        format!("{provider} accepted {model} in {latency_ms} ms.{detail}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(protocol: OpenAi, status: u16, body: Value) -> ConnectionTest {
        evaluate(
            protocol,
            "sk-secret-key",
            Ok((status, &serde_json::to_vec(&body).unwrap())),
            123,
        )
    }

    #[test]
    fn success_needs_a_2xx_completion_from_the_requested_model() {
        let ok = run(
            OpenAi::Direct,
            200,
            json!({"model": "gpt-6-luna-20260922", "output": []}),
        );
        assert!(ok.ok, "{ok:?}");
        assert_eq!(ok.model, crate::MODEL);
        assert_eq!(ok.latency_ms, 123);
        assert_eq!(ok.http_status, Some(200));
        assert!(ok.message.contains("accepted gpt-6-luna"), "{}", ok.message);
        assert!(ok.message.contains("It reports gpt-6-luna-20260922"));
        // 200 with the wrong shape, no model or another model is never success.
        for body in [
            json!({"model": "gpt-6-luna"}),
            json!({"output": []}),
            json!({"model": "gpt-4.1-mini", "output": []}),
        ] {
            assert!(!run(OpenAi::Direct, 200, body).ok);
        }
        let garbled = evaluate(OpenAi::Direct, "k", Ok((200, b"<html>")), 1);
        assert!(!garbled.ok);
    }

    #[test]
    fn provider_errors_are_shown_with_their_own_words_and_never_the_key() {
        let rejected = run(
            OpenAi::Direct,
            401,
            json!({"error": {"message": "Incorrect API key provided: sk-secret-key.", "type": "invalid_request_error", "code": "invalid_api_key"}}),
        );
        assert!(!rejected.ok);
        assert_eq!(rejected.http_status, Some(401));
        assert!(rejected.message.contains("HTTP 401"));
        assert!(rejected.message.contains("The key was rejected."));
        assert!(rejected.message.contains("Incorrect API key provided"));
        assert!(!rejected.message.contains("sk-secret-key"));
        let missing = run(
            OpenAi::OpenRouter,
            404,
            json!({"error": {"code": 404, "message": "No endpoints found for openai/gpt-6-luna."}}),
        );
        assert!(missing.message.contains("Model not found"));
        assert!(missing.message.contains("openai/gpt-6-luna"));
        assert!(missing.message.contains("No endpoints found"));
        let unknown = run(
            OpenAi::Direct,
            400,
            json!({"error": {"message": "The requested model 'gpt-6-luna' does not exist.", "type": "invalid_request_error", "param": "model", "code": "model_not_found"}}),
        );
        assert!(!unknown.ok);
        assert!(
            unknown.message.contains("Model not found"),
            "{}",
            unknown.message
        );
        assert!(unknown.message.contains("does not exist"));
        for (status, hint) in [(429, "Rate limited"), (500, "problem on its side")] {
            let reply = run(OpenAi::Direct, status, json!({}));
            assert!(
                !reply.ok && reply.message.contains(hint),
                "{}",
                reply.message
            );
        }
        let long = run(
            OpenAi::Direct,
            400,
            json!({"error": {"message": "x".repeat(5000)}}),
        );
        assert!(long.message.len() < 500);
    }

    #[test]
    fn openrouter_success_requires_the_openai_route_and_no_error() {
        let reply = |provider: Value| json!({"model": "openai/gpt-6-luna", "provider": provider, "choices": [{"message": {"content": "OK"}}]});
        assert!(run(OpenAi::OpenRouter, 200, reply(json!("OpenAI"))).ok);
        assert!(!run(OpenAi::OpenRouter, 200, reply(json!("Azure"))).ok);
        assert!(!run(OpenAi::OpenRouter, 200, reply(json!(null))).ok);
        let mut errored = reply(json!("OpenAI"));
        errored["error"] = json!({"message": "upstream failed"});
        assert!(!run(OpenAi::OpenRouter, 200, errored).ok);
    }

    #[test]
    fn no_reply_is_reported_as_such() {
        for failure in [
            NetFailure::Timeout,
            NetFailure::Unreachable,
            NetFailure::Redirected,
        ] {
            let reply = evaluate(OpenAi::Direct, "k", Err(failure), 9);
            assert!(!reply.ok);
            assert_eq!(reply.http_status, None);
        }
    }

    #[test]
    fn the_test_request_uses_the_production_model_and_reasoning_setting() {
        let direct: Value = serde_json::from_slice(&test_body(OpenAi::Direct)).unwrap();
        assert_eq!(direct["model"], crate::MODEL);
        assert_eq!(direct["reasoning"]["effort"], "none");
        assert_eq!(direct["max_output_tokens"], 16);
        let routed: Value = serde_json::from_slice(&test_body(OpenAi::OpenRouter)).unwrap();
        assert_eq!(routed["model"], crate::OPENROUTER_MODEL);
        assert_eq!(routed["provider"]["only"], json!(["openai"]));
        assert_eq!(routed["provider"]["allow_fallbacks"], false);
    }
}
