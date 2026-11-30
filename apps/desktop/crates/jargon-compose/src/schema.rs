//! The result schema sent to the model, derived from the request.
//!
//! `ModelResultV1` and the validator are the authority and do not change. A
//! small model follows the schema it is given, so the schema is narrowed to
//! make the outputs the validator would reject impossible to write: an array
//! that must be empty for this request is capped at zero items, and the
//! remaining free-form fields carry a short description of what the validator
//! accepts. Two forms exist:
//! - narrowed (`maxItems: 0`, a trimmed `change_categories` enum): for routes
//!   where the schema is a prompt or a llama.cpp grammar, which honour it.
//! - portable (same descriptions, no new keywords): for OpenAI strict
//!   structured-output routes, whose accepted keyword set is not ours to assume.
//!
//! Local routes are sent the narrowed form reduced to one outcome; see
//! `proposal_schema`.
use crate::{ComposeRequestV1, Level, ModelResultV1};
use serde_json::{json, Value};

/// What the request allows, independent of how the schema is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Allowed {
    pub mapping_refs: bool,
    pub context_ids: bool,
    pub additions: bool,
    pub capability_suggestions: bool,
}

pub(crate) fn allowed(request: &ComposeRequestV1, has_image: bool) -> Allowed {
    Allowed {
        mapping_refs: !request.definitions.is_empty() || !request.protected_spans.is_empty(),
        context_ids: !request.evidence.is_empty() || has_image,
        additions: request.controls.level == Level::High,
        capability_suggestions: !request.capabilities.is_empty(),
    }
}

fn is_proposed(variant: &Value) -> bool {
    variant["properties"]["status"]["enum"] == json!(["proposed"])
}

fn proposed_properties(schema: &mut Value) -> Option<&mut serde_json::Map<String, Value>> {
    schema
        .get_mut("oneOf")?
        .as_array_mut()?
        .iter_mut()
        .find(|variant| is_proposed(variant))?
        .get_mut("properties")?
        .as_object_mut()
}

/// A narrowed result schema reduced to its `proposed` outcome, for local routes,
/// which decode under a grammar built from it. Such a grammar writes properties
/// in schema order, so with the full union the outcome is fixed by the first
/// property name before the model has written anything it means, and a small
/// model lands on whichever outcome's first key it stumbles into. Asking only
/// for a proposal removes that guess: an edit that is not needed comes back as
/// the original text, and these routes never ask a focused choice. The
/// validator still accepts every outcome, so a server that ignores the grammar
/// is held to the same rules.
pub fn proposal_schema(result_schema: &str) -> Option<String> {
    let mut schema: Value = serde_json::from_str(result_schema).ok()?;
    let mut proposal = schema
        .get("oneOf")?
        .as_array()?
        .iter()
        .find(|variant| is_proposed(variant))?
        .clone();
    if let Some(definitions) = schema.get_mut("definitions") {
        proposal["definitions"] = definitions.take();
    }
    trim(&mut proposal);
    serde_json::to_string(&proposal).ok()
}

fn constrain(
    props: &mut serde_json::Map<String, Value>,
    name: &str,
    allowed: bool,
    narrow: bool,
    forbidden: &str,
    permitted: &str,
) {
    let Some(field) = props.get_mut(name).and_then(Value::as_object_mut) else {
        return;
    };
    if allowed {
        field.insert("description".into(), permitted.into());
    } else {
        field.insert("description".into(), forbidden.into());
        if narrow {
            field.insert("maxItems".into(), 0.into());
            // An array that must stay empty needs no item type, and dropping it
            // lets the definitions only it referenced go too.
            field.remove("items");
        }
    }
}

/// The result schema for `request` as a JSON string.
pub(crate) fn result_schema(
    request: &ComposeRequestV1,
    has_image: bool,
    narrow: bool,
) -> Result<String, serde_json::Error> {
    let allowed = allowed(request, has_image);
    let mut schema = serde_json::to_value(schemars::schema_for!(ModelResultV1))?;
    if let Some(props) = proposed_properties(&mut schema) {
        constrain(
            props,
            "applied_mapping_refs",
            allowed.mapping_refs,
            narrow,
            "Always [].",
            "Only refs supplied in the request; [] if none was used.",
        );
        constrain(
            props,
            "used_context_ids",
            allowed.context_ids,
            narrow,
            "Always [].",
            "Only ids supplied in the request; [] if none was used.",
        );
        constrain(
            props,
            "capability_suggestions",
            allowed.capability_suggestions,
            narrow,
            "Always [].",
            "Only capabilities supplied in the request; [] if none applies.",
        );
        constrain(
            props,
            "additions",
            allowed.additions,
            narrow,
            "Always []. Never put the rewrite here.",
            "[] unless suggesting. Each item is one sentence of the proposed text that starts with \"Suggested \", copied exactly into its text field. Never the whole rewrite.",
        );
        if !allowed.additions {
            if let Some(field) = props
                .get_mut("change_categories")
                .and_then(Value::as_object_mut)
            {
                if narrow {
                    field.insert(
                        "items".into(),
                        json!({"type": "string", "enum": [
                            "spelling", "punctuation", "grammar", "terminology", "structure", "style"
                        ]}),
                    );
                }
            }
        }
    }
    if allowed.additions {
        if let Some(addition) = schema["definitions"]["Addition"]["properties"].as_object_mut() {
            for (name, text) in [
                (
                    "text",
                    "Exact copy of one sentence in the proposed text; starts with \"Suggested \".",
                ),
                (
                    "occurrence",
                    "1 for the first copy of that sentence in the proposed text.",
                ),
                ("id", "Short and unique among additions."),
            ] {
                if let Some(field) = addition.get_mut(name).and_then(Value::as_object_mut) {
                    field.insert("description".into(), text.into());
                }
            }
        }
    }
    if narrow {
        trim(&mut schema);
    }
    serde_json::to_string(&schema)
}

/// Removes annotations a model gains nothing from, then definitions no longer
/// reachable from the root. Small routes pay for every byte of the schema.
fn trim(schema: &mut Value) {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for key in ["$schema", "title", "format", "minimum"] {
                    map.remove(key);
                }
                map.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    fn refs(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(Value::String(reference)) = map.get("$ref") {
                    if let Some(name) = reference.strip_prefix("#/definitions/") {
                        out.push(name.to_string());
                    }
                }
                map.values().for_each(|v| refs(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| refs(v, out)),
            _ => {}
        }
    }
    strip(schema);
    let Some(definitions) = schema
        .get("definitions")
        .and_then(Value::as_object)
        .cloned()
    else {
        return;
    };
    let mut reachable = std::collections::BTreeSet::new();
    let mut pending = Vec::new();
    let mut root = schema.clone();
    root.as_object_mut().map(|m| m.remove("definitions"));
    refs(&root, &mut pending);
    while let Some(name) = pending.pop() {
        if reachable.insert(name.clone()) {
            if let Some(definition) = definitions.get(&name) {
                refs(definition, &mut pending);
            }
        }
    }
    if let Some(map) = schema.get_mut("definitions").and_then(Value::as_object_mut) {
        map.retain(|name, _| reachable.contains(name));
    }
}
