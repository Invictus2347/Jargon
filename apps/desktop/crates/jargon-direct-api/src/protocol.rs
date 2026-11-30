//! The OpenAI wire format: Responses for OpenAI itself, Chat Completions through OpenRouter.
use crate::native_protocol::OpenAi;
use crate::Protocol;
use crate::{Error, ErrorCode, Result, MODEL, OUTPUT_TOKENS};
use serde_json::{json, Value};
const MAX_WIRE: usize = 64 * 1024;
/// Protocol-only normalization: union wrapped under result and oneOf->anyOf.
/// The canonical native validator remains authoritative after unwrapping. The children of
/// `properties` and `$defs` are names chosen by the schema, so only their values are schemas;
/// `enum` holds data.
fn normalize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(definitions) = map.remove("definitions") {
                map.insert("$defs".into(), definitions);
            }
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                if let Some(name) = reference.strip_prefix("#/definitions/") {
                    *reference = format!("#/$defs/{name}");
                }
            }
            for key in ["$schema", "title", "default"] {
                map.remove(key);
            }
            if let Some(one) = map.remove("oneOf") {
                map.insert("anyOf".into(), one);
            }
            if let Some(v) = map.remove("const") {
                map.insert("enum".into(), Value::Array(vec![v]));
            }
            for (key, child) in map.iter_mut() {
                match (key.as_str(), child) {
                    ("properties" | "$defs", Value::Object(named)) => {
                        named.values_mut().for_each(normalize)
                    }
                    ("enum", _) => {}
                    (_, child) => normalize(child),
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                normalize(value)
            }
        }
        _ => {}
    }
}
/// OpenAI's `error.code` values for an account with no money or allowance left. They arrive with
/// HTTP 429, so they must be told apart from a rate limit
/// (https://platform.openai.com/docs/guides/error-codes).
const OPENAI_QUOTA_CODES: [&str; 5] = [
    "insufficient_quota",
    "credit_balance_exhausted",
    "organization_spend_limit_exceeded",
    "project_spend_limit_exceeded",
    "organization_usage_limit_exceeded",
];
/// How the provider classified a failed request. OpenAI's own `error.type` and `error.code` are
/// more specific than the status for exhausted quota and an over-long request; OpenRouter uses
/// the status alone, with 403 meaning its moderation flagged the input and 408 a timeout
/// (https://openrouter.ai/docs/api-reference/errors).
pub(crate) fn failure_code(protocol: OpenAi, status: u16, body: &[u8]) -> ErrorCode {
    if matches!(protocol, OpenAi::Direct) {
        let value: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let kind = value["error"]["type"].as_str();
        let code = value["error"]["code"].as_str();
        if kind == Some("insufficient_quota")
            || code.is_some_and(|code| OPENAI_QUOTA_CODES.contains(&code))
        {
            return ErrorCode::QuotaExhausted;
        }
        if code == Some("context_length_exceeded") {
            return ErrorCode::InputTooLarge;
        }
    }
    match (protocol, status) {
        (_, 402) => ErrorCode::QuotaExhausted,
        (_, 413) => ErrorCode::InputTooLarge,
        (_, 400) => ErrorCode::InvalidRequest,
        (OpenAi::OpenRouter, 403) => ErrorCode::Refused,
        (_, 401 | 403) => ErrorCode::Authentication,
        (_, 404) => ErrorCode::UnavailableModel,
        (_, 408) => ErrorCode::Timeout,
        (_, 429) => ErrorCode::RateLimited,
        (_, 529) => ErrorCode::Overloaded,
        (_, 500..=599) => ErrorCode::ProviderUnavailable,
        _ => ErrorCode::MalformedResponse,
    }
}
pub(crate) fn body_for(
    protocol: OpenAi,
    policy: &str,
    data: &str,
    schema: &str,
) -> Result<Vec<u8>> {
    let mut schema: Value =
        serde_json::from_str(schema).map_err(|_| Error::before(ErrorCode::Compile))?;
    normalize(&mut schema);
    let defs = schema.as_object_mut().and_then(|m| m.remove("$defs"));
    let mut wrapper = json!({"type":"object","properties":{"result":schema},"required":["result"],"additionalProperties":false});
    if let Some(defs) = defs {
        wrapper["$defs"] = defs;
    }
    let value = match protocol {
        OpenAi::Direct => {
            json!({"model":MODEL,"store":false,"stream":false,"background":false,"max_output_tokens":OUTPUT_TOKENS,"reasoning":{"effort":"none"},"truncation":"disabled","input":[{"role":"system","content":policy},{"role":"user","content":data}],"text":{"format":{"type":"json_schema","name":"jargon_review_v1","strict":true,"schema":wrapper}}})
        }
        OpenAi::OpenRouter => {
            json!({"model":protocol.model(&()),"stream":false,"max_tokens":OUTPUT_TOKENS,"reasoning":{"effort":"none"},"messages":[{"role":"system","content":policy},{"role":"user","content":data}],"response_format":{"type":"json_schema","json_schema":{"name":"jargon_review_v1","strict":true,"schema":wrapper}},"provider":{"only":["openai"],"order":["openai"],"allow_fallbacks":false,"require_parameters":true,"data_collection":"deny"},"plugins":[],"transforms":[]})
        }
    };
    let body = serde_json::to_vec(&value).map_err(|_| Error::before(ErrorCode::Compile))?;
    if body.len() > MAX_WIRE {
        return Err(Error::before(ErrorCode::Compile));
    }
    Ok(body)
}
pub(crate) fn result(raw: &[u8]) -> Result<(String, Option<u64>, Option<u64>)> {
    let v: Value =
        serde_json::from_slice(raw).map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    if !v["model"]
        .as_str()
        .is_some_and(|model| crate::model_matches(MODEL, model))
    {
        return Err(Error::after(ErrorCode::ModelMismatch));
    }
    if v["status"] != "completed" || !v["incomplete_details"].is_null() {
        return Err(Error::after(ErrorCode::TruncatedResponse));
    }
    // A reasoning model may emit a (possibly empty) reasoning item before its
    // answer; reasoning is never output. Exactly one other item must remain.
    let outputs: Vec<&Value> = v["output"]
        .as_array()
        .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?
        .iter()
        .filter(|item| item["type"] != "reasoning")
        .collect();
    if outputs.len() != 1 {
        return Err(Error::after(ErrorCode::MalformedResponse));
    }
    let message = outputs[0];
    if message["type"] != "message"
        || message["role"] != "assistant"
        || message["status"] != "completed"
    {
        return Err(Error::after(ErrorCode::MalformedResponse));
    }
    let content = message["content"]
        .as_array()
        .filter(|a| a.len() == 1)
        .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?;
    if content[0]["type"] == "refusal" {
        return Err(Error::after(ErrorCode::Refused));
    }
    if content[0]["type"] != "output_text" {
        return Err(Error::after(ErrorCode::MalformedResponse));
    }
    let text = content[0]["text"]
        .as_str()
        .filter(|s| s.len() <= 16 * 1024)
        .ok_or_else(|| Error::after(ErrorCode::ResponseTooLarge))?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wrapper {
        result: jargon_compose::ModelResultV1,
    }
    let wrapper: Wrapper =
        serde_json::from_str(text).map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    let result = serde_json::to_string(&wrapper.result)
        .map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    Ok((
        result,
        v["usage"]["input_tokens"].as_u64(),
        v["usage"]["output_tokens"].as_u64(),
    ))
}

pub(crate) fn result_for(
    protocol: OpenAi,
    raw: &[u8],
) -> Result<(String, Option<u64>, Option<u64>)> {
    if matches!(protocol, OpenAi::Direct) {
        return result(raw);
    }
    let v: Value =
        serde_json::from_slice(raw).map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    // A provider failure can arrive with HTTP 200 and no model or provider at all; its own
    // code says what happened (https://openrouter.ai/docs/api-reference/errors).
    if !v["error"].is_null() {
        return Err(Error::after(
            match v["error"]["code"]
                .as_u64()
                .and_then(|c| u16::try_from(c).ok())
            {
                Some(code @ 400..=599) => failure_code(protocol, code, raw),
                _ => ErrorCode::ProviderUnavailable,
            },
        ));
    }
    if !v["model"]
        .as_str()
        .is_some_and(|model| crate::model_matches(crate::OPENROUTER_MODEL, model))
    {
        return Err(Error::after(ErrorCode::ModelMismatch));
    }
    if v.get("provider").is_none() {
        return Err(Error::after(ErrorCode::RouteUnverified));
    }
    if v["provider"] != "OpenAI" {
        return Err(Error::after(ErrorCode::DisallowedProcessor));
    }
    let choices = v["choices"]
        .as_array()
        .filter(|v| v.len() == 1)
        .ok_or_else(|| Error::after(ErrorCode::MalformedResponse))?;
    let choice = &choices[0];
    if choice["finish_reason"] != "stop" {
        return Err(Error::after(ErrorCode::TruncatedResponse));
    }
    if choice["message"]["role"] != "assistant"
        || !choice["message"]["tool_calls"].is_null()
        || !choice["message"]["function_call"].is_null()
    {
        return Err(Error::after(ErrorCode::MalformedResponse));
    }
    let text = choice["message"]["content"]
        .as_str()
        .filter(|s| s.len() <= 16 * 1024)
        .ok_or_else(|| Error::after(ErrorCode::ResponseTooLarge))?;
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Wrapper {
        result: jargon_compose::ModelResultV1,
    }
    let wrapper: Wrapper =
        serde_json::from_str(text).map_err(|_| Error::after(ErrorCode::MalformedResponse))?;
    Ok((
        serde_json::to_string(&wrapper.result)
            .map_err(|_| Error::after(ErrorCode::MalformedResponse))?,
        v["usage"]["prompt_tokens"].as_u64(),
        v["usage"]["completion_tokens"].as_u64(),
    ))
}

/// Image bytes exist only in zeroizing native URI/wire buffers. Borrowed serializers
/// avoid a serde_json::Value/String copy of the base64 attachment.
pub(crate) fn image_body_for(
    protocol: OpenAi,
    policy: &str,
    data: &str,
    schema: &str,
    png: &[u8],
) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    use base64::Engine;
    use serde::{ser::SerializeMap, Serialize, Serializer};
    use zeroize::Zeroizing;
    #[derive(Serialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum DirectPart<'a> {
        InputText {
            text: &'a str,
        },
        InputImage {
            image_url: &'a str,
            detail: &'static str,
        },
    }
    #[derive(Serialize)]
    struct Url<'a> {
        url: &'a str,
        detail: &'static str,
    }
    #[derive(Serialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum RouterPart<'a> {
        Text { text: &'a str },
        ImageUrl { image_url: Url<'a> },
    }
    #[derive(Serialize)]
    struct Message<'a, T> {
        role: &'a str,
        content: T,
    }
    struct Wire<'a> {
        base: serde_json::Map<String, Value>,
        protocol: OpenAi,
        policy: &'a str,
        data: &'a str,
        uri: &'a str,
    }
    impl Serialize for Wire<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
            let mut map = serializer.serialize_map(Some(self.base.len() + 1))?;
            for (key, value) in &self.base {
                map.serialize_entry(key, value)?;
            }
            match self.protocol {
                OpenAi::Direct => map.serialize_entry(
                    "input",
                    &[
                        Message {
                            role: "system",
                            content: vec![DirectPart::InputText { text: self.policy }],
                        },
                        Message {
                            role: "user",
                            content: vec![
                                DirectPart::InputText { text: self.data },
                                DirectPart::InputImage {
                                    image_url: self.uri,
                                    detail: "high",
                                },
                            ],
                        },
                    ],
                )?,
                OpenAi::OpenRouter => map.serialize_entry(
                    "messages",
                    &[
                        Message {
                            role: "system",
                            content: vec![RouterPart::Text { text: self.policy }],
                        },
                        Message {
                            role: "user",
                            content: vec![
                                RouterPart::Text { text: self.data },
                                RouterPart::ImageUrl {
                                    image_url: Url {
                                        url: self.uri,
                                        detail: "high",
                                    },
                                },
                            ],
                        },
                    ],
                )?,
            }
            map.end()
        }
    }
    if png.len() > crate::MAX_IMAGE_BYTES {
        return Err(Error::before(ErrorCode::UnsupportedModality));
    }
    let text = body_for(protocol, policy, data, schema)?;
    let mut base: serde_json::Map<String, Value> =
        serde_json::from_slice(&text).map_err(|_| Error::before(ErrorCode::Compile))?;
    base.remove("input");
    base.remove("messages");
    let capacity = base64::encoded_len(png.len(), true)
        .and_then(|n| n.checked_add(22))
        .ok_or_else(|| Error::before(ErrorCode::Compile))?;
    let mut uri = Zeroizing::new(String::with_capacity(capacity));
    uri.push_str("data:image/png;base64,");
    base64::engine::general_purpose::STANDARD.encode_string(png, &mut uri);
    // Reserve the full hard cap once: no realloc leaves an earlier image buffer unwiped.
    let mut wire = Zeroizing::new(Vec::with_capacity(crate::MAX_IMAGE_WIRE_BYTES));
    struct BoundWriter<'a>(&'a mut Vec<u8>);
    impl std::io::Write for BoundWriter<'_> {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.0.len().saturating_add(data.len()) > crate::MAX_IMAGE_WIRE_BYTES {
                return Err(std::io::Error::other("image wire limit"));
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(
        BoundWriter(&mut wire),
        &Wire {
            base,
            protocol,
            policy,
            data,
            uri: &uri,
        },
    )
    .map_err(|_| Error::before(ErrorCode::Compile))?;
    Ok(wire)
}
