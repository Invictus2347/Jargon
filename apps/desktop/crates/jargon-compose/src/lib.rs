//! Pure native prompt compilation and validation. No transport, credentials,
//! context collection, insertion or provider model call is available in this
//! crate. The one model it can use is the optional local embedding table that
//! the host loads from disk and installs for meaning-based cue matching.
mod cues;
mod lexicon;
pub mod meaning;
mod reply;
mod roles;
mod schema;
mod types;
mod vision;
pub use cues::{cues_text, select_cues, Cue};
pub use lexicon::{lexicon_text, select_packs, Pack};
pub use reply::*;
pub use roles::{
    builtin_role_brief, MAX_CUSTOM_ROLES, MAX_CUSTOM_ROLE_NAME, MAX_CUSTOM_ROLE_PROMPT,
    PERSPECTIVE_POLICY_VERSION,
};
pub use schema::proposal_schema;
use std::collections::BTreeSet;
pub use types::*;
pub use vision::*;
/// Budget part reported when a custom Prompt role does not fit the route.
pub const CUSTOM_ROLE_BUDGET: &str = "custom role";
pub const POLICY_VERSION: &str = "transform-v5";
pub const POLICY: &str = include_str!("policy-v5.txt");
/// Appended to the system text only when the request carries reply grounding, so routes with
/// small contexts pay nothing for it on ordinary requests.
pub const GROUNDING_POLICY: &str = include_str!("policy-grounding.txt");
/// Appended only when the request carries a native reading of the focused field, so the
/// destination guidance costs nothing on ordinary requests.
pub const DESTINATION_POLICY: &str = include_str!("policy-destination.txt");
/// Appended last, only when a screenshot accompanies a spoken Command, so it costs nothing
/// on any request without an image.
pub const COMMAND_IMAGE_POLICY: &str = include_str!("policy-command-image.txt");
/// Stance recorded when the spoken instruction itself is the user's response choice.
pub const SPOKEN_STANCE: &str = "Do exactly what my spoken instruction says with this text.";
const MAX_ENVELOPE: usize = 64 * 1024;
const MAX_TEXT: usize = 16 * 1024;
const MAX_RESTORED: usize = 32 * 1024;
const MARKER_PREFIX: &str = "⟦JARGON:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompileError {
    InvalidInput,
    UnsupportedPolicy,
    Budget(&'static str),
    StaleAuthority,
    StaleEvidence,
    ConflictingStyle,
    MarkerCollision,
    InvalidMarkers,
    InvalidResult,
    UnknownReference,
    InvalidAddition,
    InvalidPerspective,
    CapabilityArguments,
    UnsupportedTokenizer,
}
impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPerspective => write!(
                f,
                "Jargon composition: the selected Prompt role is missing or was not followed. Choose a role in Settings."
            ),
            Self::Budget(CUSTOM_ROLE_BUDGET) => write!(
                f,
                "This model is too small for custom roles \u{2014} pick a larger model in Models."
            ),
            _ => write!(f, "Jargon composition: {self:?}"),
        }
    }
}
impl std::error::Error for CompileError {}
type Result<T> = std::result::Result<T, CompileError>;
/// The adapter must count its actual complete wire framing and output schema
/// with the pinned tokenizer. Unknown limits/estimators must return None.
pub trait WireBudget {
    fn count_tokens(
        &self,
        policy: &str,
        data: &str,
        result_schema: &str,
        tokenizer_revision: &str,
    ) -> Option<u32>;
}
/// Argument checking uses the selected registry's real JSON Schema validator.
/// A model suggestion never gains a grant to execute.
pub trait CapabilityValidator {
    fn accepts(&self, id: &str, schema: &str, arguments: &serde_json::Value) -> bool;
}
pub struct NoCapabilities;
impl CapabilityValidator for NoCapabilities {
    fn accepts(&self, _: &str, _: &str, _: &serde_json::Value) -> bool {
        false
    }
}
#[derive(Clone)]
struct Marker {
    token: String,
    body: String,
}
/// Private immutable fields prevent adapters from silently changing controls.
/// Do not log this object: user text is available only through explicit preview
/// or the single authorized provider dispatch owned by the host.
pub struct Compiled {
    image: Option<ImageEvidenceV2>,
    request: ComposeRequestV1,
    data: String,
    schema: String,
    portable_schema: String,
    markers: Vec<Marker>,
    literal_markers: Vec<String>,
    system: String,
}
pub enum Compilation {
    Bypass { text: String, reason: &'static str },
    Prepared(Box<Compiled>),
}
pub struct Validated {
    pub result: ModelResultV1,
    pub final_text: Option<String>,
    pub receipt: ReviewReceipt,
    pub choices: Vec<(String, String)>,
    pub addition_spans: Vec<AdditionSpan>,
}
impl Compiled {
    /// The complete system text sent to the provider: the built-in policy plus,
    /// for Prompt intent, the selected role brief.
    pub fn policy(&self) -> &str {
        &self.system
    }
    pub fn payload(&self) -> &str {
        &self.data
    }
    /// The result schema derived from this request: arrays that must be empty
    /// are capped at zero items. For prompt-text routes; local routes send
    /// `proposal_schema` of it.
    pub fn result_schema(&self) -> &str {
        &self.schema
    }
    /// The same schema without keywords beyond the baseline, for OpenAI strict
    /// structured-output routes. The validator accepts the same results either way.
    pub fn portable_result_schema(&self) -> &str {
        &self.portable_schema
    }
    pub fn identity(&self) -> &Identity {
        &self.request.identity
    }
    pub fn connection(&self) -> &Connection {
        &self.request.connection
    }
}
fn encoded<T: serde::Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|_| CompileError::InvalidInput)
}
fn cap<T: serde::Serialize>(v: &T, max: usize, part: &'static str) -> Result<()> {
    if encoded(v)?.len() > max {
        Err(CompileError::Budget(part))
    } else {
        Ok(())
    }
}
fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.contains('\0')
}
fn unique<'a>(ids: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    ids.into_iter().all(|id| valid_id(id) && seen.insert(id))
}
fn text_bound(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.contains('\0')
}
/// Resolve typed settings by source precedence. Equal-specificity disagreements
/// are a choice, never arbitrary stable-sort winners. Spoken task interpretation
/// is supplied only by explicit UI choice; no natural-language setting parser.
pub fn resolve_style<T: Clone + PartialEq>(rules: &[(T, RuleRef)]) -> Result<(T, RuleRef)> {
    let priority = |s: RuleSource| match s {
        RuleSource::Neutral => 0,
        RuleSource::PersonalDefault => 1,
        RuleSource::WorkspaceSuggestion => 2,
        RuleSource::SelectedProfile => 3,
        RuleSource::Session => 4,
        RuleSource::SpokenTask => 5,
    };
    let best = rules
        .iter()
        .max_by_key(|(_, r)| priority(r.source))
        .ok_or(CompileError::InvalidInput)?;
    if rules
        .iter()
        .any(|(value, r)| priority(r.source) == priority(best.1.source) && value != &best.0)
    {
        return Err(CompileError::ConflictingStyle);
    }
    Ok(best.clone())
}
pub fn compile(
    request: ComposeRequestV1,
    current_identity: &Identity,
    current_policy: &PolicyStamp,
    budget: &dyn WireBudget,
) -> Result<Compilation> {
    compile_inner(
        request,
        current_identity,
        current_policy,
        budget,
        1,
        None,
        None,
    )
}
pub fn compile_v2(
    request: ComposeRequestV2,
    current_identity: &Identity,
    current_policy: &PolicyStamp,
    budget: &dyn WireBudget,
) -> Result<Compilation> {
    cap(&request, MAX_ENVELOPE, "V2 metadata envelope")?;
    request.validate_image()?;
    compile_inner(
        request.text,
        current_identity,
        current_policy,
        budget,
        2,
        request.image_evidence,
        request.image_reply,
    )
}
#[allow(clippy::too_many_arguments)]
fn compile_inner(
    request: ComposeRequestV1,
    current_identity: &Identity,
    current_policy: &PolicyStamp,
    budget: &dyn WireBudget,
    schema_version: u8,
    image: Option<ImageEvidenceV2>,
    image_reply: Option<ImageReplyTask>,
) -> Result<Compilation> {
    check_request(&request, current_identity, current_policy, schema_version)?;
    if let Some(reason) = bypass_reason(&request) {
        return Ok(Compilation::Bypass {
            text: request.request.text,
            reason,
        });
    }
    check_controls(&request)?;
    let (protected, markers) = protect_spans(&request)?;
    // The body ledger, credentials, route references and target identities are
    // native-only. The model sees selected evidence, never native authority.
    let mut ordinary = protected.clone();
    for marker in &markers {
        ordinary = ordinary.replace(&marker.token, "");
    }
    let literal_markers = marker_looking_tokens(&ordinary);
    let data = provider_payload(&request, protected, image.as_ref(), image_reply.as_ref())?;
    let schema = schema::result_schema(&request, image.is_some(), true)
        .map_err(|_| CompileError::InvalidInput)?;
    let portable_schema = schema::result_schema(&request, image.is_some(), false)
        .map_err(|_| CompileError::InvalidInput)?;
    cap(&data, MAX_ENVELOPE, "provider payload")?;
    let base = base_policy(&request, image.is_some(), image_reply.as_ref());
    let system = system_text(&request, &base, &data, &schema, budget)?;
    Ok(Compilation::Prepared(Box::new(Compiled {
        image,
        request,
        data,
        schema,
        portable_schema,
        markers,
        literal_markers,
        system,
    })))
}
/// Authority, identity, policy version and the request text itself, checked before any
/// bypass so a stale or malformed request never passes through unchanged.
fn check_request(
    request: &ComposeRequestV1,
    current_identity: &Identity,
    current_policy: &PolicyStamp,
    schema_version: u8,
) -> Result<()> {
    if &request.identity != current_identity || &request.policy != current_policy {
        return Err(CompileError::StaleAuthority);
    }
    if request.identity.schema_version != schema_version
        || !valid_id(&request.identity.session_id)
        || uuid::Uuid::parse_str(&request.identity.attempt_id).is_err()
        || request.request.original_revision_id == 0
        || request.request.baseline_revision_id == 0
    {
        return Err(CompileError::InvalidInput);
    }
    if request.policy.built_in_policy_version != POLICY_VERSION
        || request.policy.perspective_policy_version != PERSPECTIVE_POLICY_VERSION
    {
        return Err(CompileError::UnsupportedPolicy);
    }
    if !text_bound(&request.request.text, MAX_TEXT) {
        return Err(CompileError::Budget("request text"));
    }
    if request
        .request
        .clarification
        .as_ref()
        .is_some_and(|text| !text_bound(text, 2048))
    {
        return Err(CompileError::Budget("clarification"));
    }
    cap(request, MAX_ENVELOPE, "envelope")?;
    if let Some(task) = &request.request.reply_task {
        task.validate(&request.evidence)
            .map_err(|_| CompileError::InvalidInput)?;
        if task.user_response_instruction != request.request.text
            || request.request.intent != Intent::FluentWriting
            || request.controls.mode != Mode::Jargonize
            || request.controls.literal
            || request.controls.capability_mode != CapabilityMode::Off
            || !request.capabilities.is_empty()
        {
            return Err(CompileError::InvalidInput);
        }
    }
    Ok(())
}
/// Requests that are inserted as spoken and never reach a provider.
fn bypass_reason(request: &ComposeRequestV1) -> Option<&'static str> {
    if request.controls.literal {
        Some("literal")
    } else if request.controls.mode == Mode::Dictate {
        Some("dictate")
    } else if request.request.exact_code_phrase && !request.request.rewrite_expanded_prompt {
        Some("exact_code_phrase")
    } else {
        None
    }
}
/// Role, locale, route limits and the selected native inputs, each within its budget.
fn check_controls(request: &ComposeRequestV1) -> Result<()> {
    // The custom brief only shapes Prompt intent; other writing keeps working
    // when a profile's saved role was deleted.
    match (&request.controls.perspective, &request.controls.custom_role) {
        (Perspective::Custom, Some(role)) if role.is_valid() => {}
        (Perspective::Custom, None) if request.request.intent != Intent::Prompt => {}
        (Perspective::Custom, _) | (_, Some(_)) => return Err(CompileError::InvalidPerspective),
        _ => {}
    }
    if !["en-US", "en-GB"].contains(&request.effective_style.locale.as_str()) {
        return Err(CompileError::InvalidInput);
    }
    if request.connection.context_tokens == 0
        || request.connection.output_tokens == 0
        || request.connection.output_tokens > 2048
        || !valid_id(&request.connection.tokenizer_revision)
    {
        return Err(CompileError::UnsupportedTokenizer);
    }
    if request.definitions.len() > 20
        || request.capabilities.len() > 10
        || !unique(
            request
                .definitions
                .iter()
                .map(|d| d.reference.mapping_id.as_str()),
        )
        || !unique(request.evidence.iter().map(|e| e.id.as_str()))
        || !unique(request.capabilities.iter().map(|c| c.id.as_str()))
    {
        return Err(CompileError::InvalidInput);
    }
    if request.controls.context_scope == ContextScope::Off && !request.evidence.is_empty() {
        return Err(CompileError::InvalidInput);
    }
    if request.controls.capability_mode == CapabilityMode::Off && !request.capabilities.is_empty() {
        return Err(CompileError::InvalidInput);
    }
    if !request.controls.mappings_enabled
        && (!request.definitions.is_empty() || !request.protected_spans.is_empty())
    {
        return Err(CompileError::InvalidInput);
    }
    for evidence in &request.evidence {
        if evidence.age_ms > 30_000 || evidence.consent_revision != request.policy.consent_revision
        {
            return Err(CompileError::StaleEvidence);
        }
    }
    cap(&request.evidence, MAX_TEXT, "evidence")?;
    cap(&request.definitions, MAX_TEXT, "definitions")?;
    cap(&request.effective_style, 4096, "preferences")?;
    cap(&request.capabilities, 8192, "capabilities")?;
    Ok(())
}
/// Replaces each protected span with a per-attempt marker token, returning the protected
/// text and the markers that restore it.
fn protect_spans(request: &ComposeRequestV1) -> Result<(String, Vec<Marker>)> {
    // All marker-looking text in input is ordinary user data. Collision rejection
    // asks for another attempt; it never treats an existing token as authority.
    let nonce = &request.identity.attempt_id;
    let marker_namespace = format!("{MARKER_PREFIX}{nonce}:");
    if encoded(request)?.contains(&marker_namespace) {
        return Err(CompileError::MarkerCollision);
    }
    let mut markers = Vec::new();
    let mut protected = String::new();
    let mut cursor = 0;
    for (index, span) in request.protected_spans.iter().enumerate() {
        let start = span.baseline_start as usize;
        let end = span.baseline_end as usize;
        if start < cursor
            || start >= end
            || span.original_start >= span.original_end
            || request.request.text.get(start..end) != Some(span.exact_expansion.as_str())
            || !valid_id(&span.reference.mapping_id)
        {
            return Err(CompileError::InvalidInput);
        }
        protected.push_str(
            request
                .request
                .text
                .get(cursor..start)
                .ok_or(CompileError::InvalidInput)?,
        );
        let token = format!("{marker_namespace}{index}⟧");
        protected.push_str(&token);
        markers.push(Marker {
            token,
            body: span.exact_expansion.clone(),
        });
        cursor = end;
    }
    protected.push_str(&request.request.text[cursor..]);
    if request
        .protected_spans
        .iter()
        .map(|s| s.exact_expansion.len())
        .sum::<usize>()
        > MAX_RESTORED
    {
        return Err(CompileError::Budget("protected expansions"));
    }
    Ok((protected, markers))
}
/// The user data sent beside the policy: options, the protected request, and only the
/// evidence and tasks the host selected.
fn provider_payload(
    request: &ComposeRequestV1,
    protected: String,
    image: Option<&ImageEvidenceV2>,
    image_reply: Option<&ImageReplyTask>,
) -> Result<String> {
    let mut payload = serde_json::json!({
        "options":{"intent":request.request.intent,"level":request.controls.level,"perspective":request.controls.perspective,"tone":request.effective_style.tone,"format":request.effective_style.format,"length":request.effective_style.length,"locale":request.effective_style.locale},
        "user_request":protected,"definitions":request.definitions,"evidence":request.evidence,"capabilities":request.capabilities
    });
    if let Some(role) = &request.controls.custom_role {
        payload["options"]["custom_role_name"] = serde_json::Value::String(role.name.clone());
    }
    if let Some(clarification) = &request.request.clarification {
        payload["clarification"] = serde_json::Value::String(clarification.clone());
    }
    if let Some(task) = &request.request.reply_task {
        payload["reply_task"] =
            serde_json::to_value(task).map_err(|_| CompileError::InvalidInput)?;
    }
    if let Some(image) = image {
        payload["image_evidence"] =
            serde_json::to_value(image).map_err(|_| CompileError::InvalidInput)?;
    }
    if let Some(reply) = image_reply {
        payload["image_reply"] =
            serde_json::to_value(reply).map_err(|_| CompileError::InvalidInput)?;
    }
    encoded(&payload)
}
/// The built-in policy plus the guidance blocks this request needs, in a fixed order.
fn base_policy(
    request: &ComposeRequestV1,
    has_image: bool,
    image_reply: Option<&ImageReplyTask>,
) -> String {
    let grounded = request
        .request
        .reply_task
        .as_ref()
        .is_some_and(|t| t.grounding.is_some())
        || image_reply.is_some_and(|r| r.grounding.is_some());
    let has_destination = request
        .request
        .reply_task
        .as_ref()
        .is_some_and(|t| t.destination.is_some())
        || image_reply.is_some_and(|r| r.destination.is_some());
    let command_image = has_image
        && (request.request.reply_task.is_some()
            || image_reply.is_some_and(|r| r.custom_stance.as_deref() == Some(SPOKEN_STANCE)));
    let mut base = POLICY.to_string();
    if grounded {
        base.push_str("\n\n");
        base.push_str(GROUNDING_POLICY);
    }
    if has_destination {
        base.push_str("\n\n");
        base.push_str(DESTINATION_POLICY);
    }
    if command_image {
        base.push_str("\n\n");
        base.push_str(COMMAND_IMAGE_POLICY);
    }
    base
}
/// Prefers the full role brief and falls back to the compact brief only when the route's
/// context cannot fit it. The last counted text is what is sent.
fn system_text(
    request: &ComposeRequestV1,
    base: &str,
    data: &str,
    schema: &str,
    budget: &dyn WireBudget,
) -> Result<String> {
    let fits = |system: &str| -> Result<bool> {
        let used = budget
            .count_tokens(system, data, schema, &request.connection.tokenizer_revision)
            .ok_or(CompileError::UnsupportedTokenizer)?;
        Ok(used
            .checked_add(request.connection.output_tokens)
            .is_some_and(|n| n <= request.connection.context_tokens))
    };
    // Domain vocabulary is selected from the spoken request itself (not the
    // marker-protected copy) and only ever reaches Prompt intent.
    let (packs, cues) = if request.request.intent == Intent::Prompt {
        (
            lexicon::select_packs(&request.request.text, request.controls.perspective),
            cues::select_cues(&request.request.text, request.controls.perspective),
        )
    } else {
        (Vec::new(), Vec::new())
    };
    for compact in [false, true] {
        let Some(text) = roles::system_text(
            base,
            request.request.intent,
            request.controls.perspective,
            request.controls.custom_role.as_ref(),
            &packs,
            &cues,
            request.controls.level,
            compact,
        ) else {
            continue;
        };
        if fits(&text)? {
            return Ok(text);
        }
    }
    // A custom role has no compact form, so on a small-context route the only
    // fix is a larger model: say so plainly instead of a bare budget code.
    let custom_role = request.request.intent == Intent::Prompt
        && request.controls.perspective == Perspective::Custom
        && request.controls.custom_role.is_some();
    Err(CompileError::Budget(if custom_role {
        CUSTOM_ROLE_BUDGET
    } else {
        "model context"
    }))
}
fn check_perspective(selected: Perspective, resolved: ResolvedPerspective) -> Result<()> {
    let expected = match selected {
        Perspective::Auto if resolved == ResolvedPerspective::Custom => {
            return Err(CompileError::InvalidPerspective)
        }
        Perspective::Auto => return Ok(()),
        Perspective::SoftwareEngineer => ResolvedPerspective::SoftwareEngineer,
        Perspective::Founder => ResolvedPerspective::Founder,
        Perspective::WebDesigner => ResolvedPerspective::WebDesigner,
        Perspective::Marketer => ResolvedPerspective::Marketer,
        Perspective::Physician => ResolvedPerspective::Physician,
        Perspective::Lawyer => ResolvedPerspective::Lawyer,
        Perspective::Researcher => ResolvedPerspective::Researcher,
        Perspective::ProductManager => ResolvedPerspective::ProductManager,
        Perspective::Writer => ResolvedPerspective::Writer,
        Perspective::GameDeveloper => ResolvedPerspective::GameDeveloper,
        Perspective::AgenticEngineer => ResolvedPerspective::AgenticEngineer,
        Perspective::SocialMediaCreator => ResolvedPerspective::SocialMediaCreator,
        Perspective::DataAnalyst => ResolvedPerspective::DataAnalyst,
        Perspective::DevopsEngineer => ResolvedPerspective::DevopsEngineer,
        Perspective::AiVisualCreator => ResolvedPerspective::AiVisualCreator,
        Perspective::SecurityEngineer => ResolvedPerspective::SecurityEngineer,
        Perspective::Custom => ResolvedPerspective::Custom,
    };
    if expected == resolved {
        Ok(())
    } else {
        Err(CompileError::InvalidPerspective)
    }
}
fn metadata(items: &[String]) -> bool {
    items.len() <= 10 && items.iter().all(|s| text_bound(s, 1024))
}
fn marker_looking_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut remaining = text;
    while let Some(start) = remaining.find(MARKER_PREFIX) {
        remaining = &remaining[start..];
        let end = remaining
            .find('⟧')
            .map(|i| i + '⟧'.len_utf8())
            .unwrap_or(remaining.len());
        tokens.push(remaining[..end].to_owned());
        remaining = &remaining[end..];
    }
    tokens
}
fn restore(text: &str, markers: &[Marker], literal_markers: &[String]) -> Result<String> {
    let mut cursor = 0;
    for marker in markers {
        if text.matches(&marker.token).count() != 1 {
            return Err(CompileError::InvalidMarkers);
        }
        let position = text
            .find(&marker.token)
            .ok_or(CompileError::InvalidMarkers)?;
        if position < cursor {
            return Err(CompileError::InvalidMarkers);
        }
        cursor = position + marker.token.len();
    }
    // Reject invented tokens in the generated marker namespace. User-supplied
    // marker-like prose is separately preserved and reviewed as ordinary text.
    let mut residual = text.to_owned();
    for marker in markers {
        residual = residual.replace(&marker.token, "");
    }
    if marker_looking_tokens(&residual) != literal_markers {
        return Err(CompileError::InvalidMarkers);
    }
    let mut output = text.to_owned();
    for marker in markers {
        output = output.replace(&marker.token, &marker.body);
    }
    if output.len() > MAX_RESTORED {
        return Err(CompileError::Budget("restored text"));
    }
    Ok(output)
}
fn material_flags(original: &str, proposed: &str) -> Vec<String> {
    let tokens = |s: &str| {
        s.split(|c: char| c.is_whitespace() || [',', ';', '(', ')', '!', '?'].contains(&c))
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('.').to_owned())
            .collect::<Vec<_>>()
    };
    let before = tokens(original);
    let after = tokens(proposed);
    let mut flags = Vec::new();
    let units = [
        "mg", "g", "kg", "mcg", "ml", "mL", "l", "L", "mm", "cm", "m", "km", "ms", "s", "sec",
        "seconds", "minutes", "hours", "days", "weeks", "months", "years", "%", "USD", "EUR",
        "GBP",
    ];
    let quantities = |xs: &Vec<String>| {
        xs.windows(2)
            .filter(|w| w[0].chars().any(|c| c.is_numeric()) && units.contains(&w[1].as_str()))
            .map(|w| format!("{} {}", w[0], w[1]))
            .collect::<BTreeSet<_>>()
    };
    if quantities(&before) != quantities(&after) {
        flags.push("units_changed".into());
    }
    let protected = |xs: &Vec<String>| {
        xs.iter()
            .filter(|s| s.chars().any(|c| c.is_numeric()) || s.contains("://") || s.contains('@'))
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    if protected(&before) != protected(&after) {
        flags.push("quantities_or_addresses_changed".into());
    }
    let words = |xs: &Vec<String>| xs.iter().map(|s| s.to_lowercase()).collect::<BTreeSet<_>>();
    let b = words(&before);
    let a = words(&after);
    let obligation = [
        "not",
        "never",
        "no",
        "don't",
        "cannot",
        "can't",
        "might",
        "may",
        "must",
        "will",
        "promise",
        "approximately",
        "about",
    ];
    if obligation.iter().any(|w| b.contains(*w) != a.contains(*w)) {
        flags.push("negation_uncertainty_or_obligation_changed".into());
    }
    let names = before
        .iter()
        .filter(|s| s.chars().next().is_some_and(char::is_uppercase) && s.chars().count() > 1);
    if names.clone().any(|s| !after.contains(s)) {
        flags.push("name_or_capitalized_term_changed".into());
    }
    flags
}
pub fn validate(
    compiled: &Compiled,
    json: &str,
    current_identity: &Identity,
    current_policy: &PolicyStamp,
    capabilities: &dyn CapabilityValidator,
) -> Result<Validated> {
    let r = &compiled.request;
    if &r.identity != current_identity || &r.policy != current_policy {
        return Err(CompileError::StaleAuthority);
    }
    if json.len() > MAX_TEXT {
        return Err(CompileError::Budget("model response"));
    }
    let mut result: ModelResultV1 =
        serde_json::from_str(json).map_err(|_| CompileError::InvalidResult)?;
    let mut receipt = review_receipt(compiled, &result);
    let mut final_text = None;
    let mut choices = vec![];
    let mut addition_spans = vec![];
    match &mut result {
        ModelResultV1::Proposed {
            text,
            change_categories,
            applied_mapping_refs,
            used_context_ids,
            resolved_perspective,
            additions,
            assumptions,
            warnings,
            capability_suggestions,
        } => {
            check_perspective(r.controls.perspective, *resolved_perspective)?;
            if !text_bound(text, MAX_TEXT)
                || change_categories.len() > 7
                || additions.len() > 10
                || capability_suggestions.len() > 10
                || !metadata(assumptions)
                || !metadata(warnings)
            {
                return Err(CompileError::InvalidResult);
            }
            check_references(compiled, used_context_ids, applied_mapping_refs)?;
            if r.controls.level != Level::High
                && (!additions.is_empty()
                    || change_categories.contains(&ChangeCategory::SuggestedApproach))
            {
                return Err(CompileError::InvalidAddition);
            }
            let restored = restore(text, &compiled.markers, &compiled.literal_markers)?;
            addition_spans = locate_additions(&restored, additions)?;
            check_suggestions(r, capability_suggestions, capabilities)?;
            receipt.material_flags = material_flags(&r.request.text, &restored);
            if !assumptions.is_empty() {
                receipt
                    .material_flags
                    .push("assumptions_require_review".into());
            }
            // First-release semantic proposals always require the user's review.
            receipt.requires_review = true;
            receipt.resolved_perspective = Some(*resolved_perspective);
            *text = restored.clone();
            final_text = Some(restored);
        }
        ModelResultV1::Unchanged {
            resolved_perspective,
            ..
        } => {
            check_perspective(r.controls.perspective, *resolved_perspective)?;
            receipt.resolved_perspective = Some(*resolved_perspective);
            final_text = Some(r.request.text.clone());
        }
        ModelResultV1::NeedsChoice {
            question,
            choices: options,
        } => {
            choices = wrap_choices(compiled, question, options)?;
            receipt.requires_review = true;
        }
        ModelResultV1::Unavailable { .. } => {}
    }
    Ok(Validated {
        result,
        final_text,
        receipt,
        choices,
        addition_spans,
    })
}
/// The receipt before outcome-specific review: what was selected and under which authority.
fn review_receipt(compiled: &Compiled, result: &ModelResultV1) -> ReviewReceipt {
    let r = &compiled.request;
    let mut selected_mapping_refs: Vec<_> =
        r.definitions.iter().map(|d| d.reference.clone()).collect();
    for span in &r.protected_spans {
        if !selected_mapping_refs.contains(&span.reference) {
            selected_mapping_refs.push(span.reference.clone());
        }
    }
    ReviewReceipt {
        outcome: match result {
            ModelResultV1::Proposed { .. } => "proposed",
            ModelResultV1::Unchanged { .. } => "unchanged",
            ModelResultV1::NeedsChoice { .. } => "needs_choice",
            ModelResultV1::Unavailable { .. } => "unavailable",
        }
        .into(),
        selected_mapping_refs,
        selected_context_ids: r
            .evidence
            .iter()
            .map(|e| e.id.clone())
            .chain(compiled.image.iter().map(|image| image.image_id.clone()))
            .collect(),
        identity: r.identity.clone(),
        policy: r.policy.clone(),
        level: r.controls.level,
        selected_perspective: r.controls.perspective,
        selected_role_name: r
            .controls
            .custom_role
            .as_ref()
            .map(|role| role.name.clone()),
        resolved_perspective: None,
        intent: r.request.intent,
        style: r.effective_style.clone(),
        connection_profile_id: r.connection.connection_profile_id.clone(),
        model_profile_revision: r.connection.model_profile_revision,
        material_flags: vec![],
        requires_review: false,
    }
}
/// True when `id` names evidence or the image that was actually sent.
fn known_context(compiled: &Compiled, id: &str) -> bool {
    compiled.request.evidence.iter().any(|e| e.id == id)
        || compiled
            .image
            .as_ref()
            .is_some_and(|image| image.image_id == id)
}
/// A proposal may cite only context and mappings that were sent, each at most once.
fn check_references(
    compiled: &Compiled,
    used_context_ids: &[String],
    applied_mapping_refs: &[MappingRef],
) -> Result<()> {
    let r = &compiled.request;
    if !unique(used_context_ids.iter().map(String::as_str))
        || used_context_ids
            .iter()
            .any(|id| !known_context(compiled, id))
    {
        return Err(CompileError::UnknownReference);
    }
    if !unique(applied_mapping_refs.iter().map(|v| v.mapping_id.as_str()))
        || applied_mapping_refs.iter().any(|id| {
            !r.definitions.iter().any(|d| &d.reference == id)
                && !r.protected_spans.iter().any(|d| &d.reference == id)
        })
    {
        return Err(CompileError::UnknownReference);
    }
    Ok(())
}
/// Each addition must be labeled, bounded and found verbatim in the restored text, and no
/// two may overlap.
fn locate_additions(restored: &str, additions: &[Addition]) -> Result<Vec<AdditionSpan>> {
    if !unique(additions.iter().map(|a| a.id.as_str())) {
        return Err(CompileError::InvalidAddition);
    }
    let mut spans: Vec<AdditionSpan> = Vec::with_capacity(additions.len());
    for addition in additions {
        if !text_bound(&addition.text, 1024)
            || !text_bound(&addition.rationale, 1024)
            || !addition.text.starts_with("Suggested ")
            || addition.occurrence == 0
        {
            return Err(CompileError::InvalidAddition);
        }
        let (start, _) = restored
            .match_indices(&addition.text)
            .nth(addition.occurrence as usize - 1)
            .ok_or(CompileError::InvalidAddition)?;
        let end = start + addition.text.len();
        if spans
            .iter()
            .any(|s| start < s.end_utf8 as usize && end > s.start_utf8 as usize)
        {
            return Err(CompileError::InvalidAddition);
        }
        spans.push(AdditionSpan {
            addition_id: addition.id.clone(),
            start_utf8: start as u32,
            end_utf8: end as u32,
        });
    }
    Ok(spans)
}
/// Suggestions may name only offered capabilities, with arguments the registry accepts.
fn check_suggestions(
    r: &ComposeRequestV1,
    suggestions: &[CapabilitySuggestion],
    capabilities: &dyn CapabilityValidator,
) -> Result<()> {
    for suggestion in suggestions {
        let candidate = r
            .capabilities
            .iter()
            .find(|c| c.id == suggestion.capability_id)
            .ok_or(CompileError::UnknownReference)?;
        if !text_bound(&suggestion.reason, 1024) || suggestion.arguments_json.len() > 1024 {
            return Err(CompileError::InvalidResult);
        }
        let args = serde_json::from_str(&suggestion.arguments_json)
            .map_err(|_| CompileError::CapabilityArguments)?;
        if !capabilities.accepts(&candidate.id, &candidate.parameter_schema, &args) {
            return Err(CompileError::CapabilityArguments);
        }
    }
    Ok(())
}
/// Native ids for each interpretation the model offered, plus the always-present choice to
/// keep the user's wording.
fn wrap_choices(
    compiled: &Compiled,
    question: &str,
    options: &[Choice],
) -> Result<Vec<(String, String)>> {
    let attempt = &compiled.request.identity.attempt_id;
    if !text_bound(question, 2048) || options.is_empty() || options.len() > 3 {
        return Err(CompileError::InvalidResult);
    }
    let mut choices = Vec::with_capacity(options.len() + 1);
    for (n, c) in options.iter().enumerate() {
        if !text_bound(&c.interpretation, 2048)
            || c.evidence_refs.len() > 20
            || c.evidence_refs
                .iter()
                .any(|id| !known_context(compiled, id))
        {
            return Err(CompileError::UnknownReference);
        }
        choices.push((format!("{attempt}:choice:{n}"), c.interpretation.clone()));
    }
    choices.push((format!("{attempt}:keep"), "Keep my wording".into()));
    Ok(choices)
}
#[cfg(test)]
mod tests;
