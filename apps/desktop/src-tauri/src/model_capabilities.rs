//! Model facts are native evidence, not renderer feature flags or name heuristics.
use jargon_vault::{DocumentKind, Vault};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
const DOCUMENT: &str = "58736068-02fc-4d38-ab29-509cb235566b";
macro_rules! enums { ($name:ident { $($variant:ident),+ }) => {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
    #[serde(rename_all = "snake_case")]
    pub enum $name { $($variant),+ }
}; }
enums!(CapabilityKnowledge {
    Unknown,
    Supported,
    Unsupported
});
enums!(EvidenceState {
    Unknown,
    Passed,
    Failed
});
enums!(ConnectionState {
    Disconnected,
    Configured,
    Connected,
    Expired,
    Unavailable
});
enums!(AuthenticationMethod {
    Local,
    ApiKey,
    OAuth
});
enums!(QuotaState {
    Unknown,
    Available,
    Exhausted,
    NotApplicable
});
enums!(ModelFeature {
    Dictation,
    ExactExpansion,
    TextRewrite,
    SelectedTextReply,
    ScreenshotUnderstanding,
    SyntheticImageProbe
});
enums!(FeatureStage { Capture, Dispatch });
enums!(FeatureState {
    Available,
    Experimental,
    Unavailable
});
enums!(BlockReason {
    NoModel,
    TextInputUnsupported,
    ImageInputUnsupported,
    AdapterUnsupported,
    CapabilityUnverified,
    ProfileUnqualified,
    Disconnected,
    AuthenticationExpired,
    ModelUnavailable,
    QuotaExhausted,
    RouteDisallowed,
    PermissionMissing,
    SourceScopeMissing,
    TextConsentMissing,
    ImageConsentMissing,
    PreviewConfirmationMissing,
    ImageLimitsUnknown,
    ProbeAuthorizationMissing,
    CapabilityChanged
});
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ModelBinding {
    pub connection_id: String,
    pub origin: String,
    pub model_id: String,
    pub model_revision: Option<String>,
    pub route_revision: String,
    pub adapter_revision: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct CapabilityEvidence {
    pub state: EvidenceState,
    pub reference: Option<String>,
    pub recorded_at: Option<String>,
}
impl Default for CapabilityEvidence {
    fn default() -> Self {
        Self {
            state: EvidenceState::Unknown,
            reference: None,
            recorded_at: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ImageCapabilityLimits {
    pub mime_types: Vec<String>,
    pub max_images: u32,
    pub max_bytes: u32,
    pub max_edge: u32,
    pub max_pixels: u32,
    pub max_wire_bytes: u32,
    pub estimator_revision: String,
    pub preprocessing_revision: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ModelCapabilityProfile {
    pub id: String,
    pub revision: u32,
    pub binding: ModelBinding,
    pub declared_text: CapabilityKnowledge,
    pub declared_images: CapabilityKnowledge,
    pub adapter_text: bool,
    pub adapter_images: bool,
    pub structured_output: CapabilityKnowledge,
    pub output_protocol_revision: String,
    pub context_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    pub image_limits: Option<ImageCapabilityLimits>,
    pub documentation_url: Option<String>,
    pub documentation_checked_at: Option<String>,
    pub text_probe: CapabilityEvidence,
    pub image_probe: CapabilityEvidence,
    pub text_quality: CapabilityEvidence,
    pub image_quality: CapabilityEvidence,
}
impl ModelCapabilityProfile {
    /// Exact native registration facts; cannot infer images from a model name.
    pub fn text_adapter(
        id: String,
        binding: ModelBinding,
        declared_images: CapabilityKnowledge,
        context_tokens: u32,
        output_tokens: u32,
    ) -> Self {
        Self {
            id,
            revision: 1,
            binding,
            declared_text: CapabilityKnowledge::Supported,
            declared_images,
            adapter_text: true,
            adapter_images: false,
            structured_output: CapabilityKnowledge::Supported,
            output_protocol_revision: "compose-v1-validated".into(),
            context_tokens: Some(context_tokens),
            output_tokens: Some(output_tokens),
            image_limits: None,
            documentation_url: None,
            documentation_checked_at: None,
            text_probe: CapabilityEvidence::default(),
            image_probe: CapabilityEvidence::default(),
            text_quality: CapabilityEvidence::default(),
            image_quality: CapabilityEvidence::default(),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        let bounded =
            |v: &str| !v.trim().is_empty() && v.len() <= 512 && !v.chars().any(char::is_control);
        if self.revision == 0
            || ![
                &self.id,
                &self.binding.connection_id,
                &self.binding.origin,
                &self.binding.model_id,
                &self.binding.route_revision,
                &self.binding.adapter_revision,
                &self.output_protocol_revision,
            ]
            .into_iter()
            .all(|v| bounded(v))
        {
            return Err("Capability profile identity is incomplete.".into());
        }
        if self.context_tokens.is_some_and(|n| n == 0)
            || self.output_tokens.is_some_and(|n| n == 0)
            || matches!((self.context_tokens, self.output_tokens), (Some(c), Some(o)) if o >= c)
        {
            return Err("Capability token limits are invalid.".into());
        }
        for evidence in [
            &self.text_probe,
            &self.image_probe,
            &self.text_quality,
            &self.image_quality,
        ] {
            if evidence.state != EvidenceState::Unknown
                && (!evidence.reference.as_deref().is_some_and(bounded)
                    || !evidence.recorded_at.as_deref().is_some_and(bounded))
            {
                return Err("Verified evidence requires its source revision and date.".into());
            }
        }
        if let Some(limits) = &self.image_limits {
            if limits.max_images != 1
                || limits.max_bytes == 0
                || limits.max_bytes > 4 * 1024 * 1024
                || limits.max_edge == 0
                || limits.max_edge > 2048
                || limits.max_pixels == 0
                || limits.max_pixels > 2_000_000
                || limits.max_wire_bytes == 0
                || limits.max_wire_bytes > 6 * 1024 * 1024
                || limits.mime_types.is_empty()
                || !limits
                    .mime_types
                    .iter()
                    .all(|m| ["image/png", "image/jpeg"].contains(&m.as_str()))
                || !bounded(&limits.estimator_revision)
                || !bounded(&limits.preprocessing_revision)
            {
                return Err("Image limits require a qualified bounded native estimator.".into());
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityFacts {
    pub session_generation: u32,
    pub connection: ConnectionState,
    pub authentication: AuthenticationMethod,
    pub quota: QuotaState,
    pub speech_installed: bool,
    pub microphone_allowed: bool,
    pub route_allowed: bool,
    pub policy_revision: u32,
    pub permission_revision: u32,
    pub consent_revision: u32,
    pub accessibility_allowed: bool,
    pub screen_recording_allowed: bool,
    pub source_scope_allowed: bool,
    pub text_consent: bool,
    pub image_consent: bool,
    pub preview_confirmed: bool,
    pub local_preview_requested: bool,
    pub experimental_text_requested: bool,
    pub synthetic_probe_authorized: bool,
}
#[derive(Clone, Debug, Serialize, JsonSchema, TS)]
pub struct FeatureAvailability {
    pub feature: ModelFeature,
    pub profile_id: Option<String>,
    pub profile_revision: Option<u32>,
    pub state: FeatureState,
    pub capture_allowed: bool,
    pub dispatch_allowed: bool,
    pub capture_reasons: Vec<BlockReason>,
    pub dispatch_reasons: Vec<BlockReason>,
    pub repair_actions: Vec<String>,
    pub warnings: Vec<String>,
}
fn push(reasons: &mut Vec<BlockReason>, reason: BlockReason) {
    if !reasons.contains(&reason) {
        reasons.push(reason);
    }
}
/// One sentence the user can act on. Every remedy names where to go.
fn repair(feature: ModelFeature, reason: BlockReason) -> &'static str {
    let image = matches!(
        feature,
        ModelFeature::ScreenshotUnderstanding | ModelFeature::SyntheticImageProbe
    );
    match reason {
        BlockReason::NoModel if feature == ModelFeature::Dictation => {
            "Download a speech model in Models."
        }
        BlockReason::NoModel => "Connect a rewriter in Providers.",
        BlockReason::ImageInputUnsupported
        | BlockReason::AdapterUnsupported
        | BlockReason::ImageLimitsUnknown
            if image =>
        {
            "This rewriter can\u{2019}t take images. Connect a vision-capable provider (OpenAI API, OpenRouter, Anthropic or ChatGPT) in Providers."
        }
        BlockReason::TextInputUnsupported
        | BlockReason::ImageInputUnsupported
        | BlockReason::AdapterUnsupported
        | BlockReason::ImageLimitsUnknown
        | BlockReason::CapabilityUnverified
        | BlockReason::ProfileUnqualified
        | BlockReason::RouteDisallowed => {
            "This rewriter isn\u{2019}t ready. Reconnect it or choose another in Models."
        }
        BlockReason::Disconnected
        | BlockReason::AuthenticationExpired
        | BlockReason::ModelUnavailable => "Reconnect the rewriter in Models, or choose another.",
        BlockReason::QuotaExhausted => {
            "Your provider reports no remaining quota. Check your plan with the provider."
        }
        BlockReason::PermissionMissing if feature == ModelFeature::Dictation => {
            "Allow Microphone in Setup health."
        }
        BlockReason::PermissionMissing if image => {
            "Allow Screen Recording in Settings \u{203a} General \u{203a} Use what\u{2019}s on screen."
        }
        BlockReason::PermissionMissing => "Allow Accessibility in Setup health.",
        BlockReason::SourceScopeMissing => {
            "Focus an ordinary app window. Jargon never reads password managers or the lock screen."
        }
        BlockReason::TextConsentMissing => "Turn on text sharing for this provider in Providers.",
        BlockReason::ImageConsentMissing => {
            "Turn on \u{201c}Screenshots of your focused window\u{201d} for this provider in Providers."
        }
        BlockReason::PreviewConfirmationMissing => {
            "You approve each screenshot in the draft before it is sent."
        }
        BlockReason::ProbeAuthorizationMissing => "Choose a different rewriter in Models.",
        BlockReason::CapabilityChanged => "The rewriter changed. Start the rewrite again.",
    }
}
pub fn evaluate_feature(
    feature: ModelFeature,
    profile: Option<&ModelCapabilityProfile>,
    facts: &AvailabilityFacts,
) -> FeatureAvailability {
    if feature == ModelFeature::ExactExpansion {
        return exact_expansion(feature);
    }
    if feature == ModelFeature::Dictation {
        return dictation(feature, facts);
    }
    let image = matches!(
        feature,
        ModelFeature::ScreenshotUnderstanding | ModelFeature::SyntheticImageProbe
    );
    let mut assessment = Assessment::default();
    match profile {
        Some(profile) => assessment.check_profile(feature, image, profile, facts),
        None => push(&mut assessment.capture, BlockReason::NoModel),
    }
    assessment.check_connection(facts);
    assessment
        .dispatch
        .extend(assessment.capture.iter().copied());
    assessment.check_feature(feature, image, facts);
    assessment.finish(feature, profile)
}
/// Exact expansion is local text replacement: always available, never a model request.
fn exact_expansion(feature: ModelFeature) -> FeatureAvailability {
    FeatureAvailability {
        feature,
        profile_id: None,
        profile_revision: None,
        state: FeatureState::Available,
        capture_allowed: false,
        dispatch_allowed: false,
        capture_reasons: vec![],
        dispatch_reasons: vec![],
        repair_actions: vec![],
        warnings: vec!["Exact expansion needs no model request.".into()],
    }
}
/// Dictation depends only on the local speech model and the microphone.
fn dictation(feature: ModelFeature, facts: &AvailabilityFacts) -> FeatureAvailability {
    let mut capture = Vec::new();
    if !facts.speech_installed {
        push(&mut capture, BlockReason::NoModel);
    }
    if !facts.microphone_allowed {
        push(&mut capture, BlockReason::PermissionMissing);
    }
    FeatureAvailability {
        feature,
        profile_id: None,
        profile_revision: None,
        state: if capture.is_empty() {
            FeatureState::Available
        } else {
            FeatureState::Unavailable
        },
        capture_allowed: capture.is_empty(),
        dispatch_allowed: false,
        repair_actions: capture.iter().map(|r| repair(feature, *r).into()).collect(),
        capture_reasons: capture,
        dispatch_reasons: vec![],
        warnings: vec!["Speech stays local; remote model state does not control dictation.".into()],
    }
}
/// Reasons found so far, in the order they are reported.
#[derive(Default)]
struct Assessment {
    capture: Vec<BlockReason>,
    dispatch: Vec<BlockReason>,
    warnings: Vec<String>,
    experimental: bool,
}
impl Assessment {
    fn check_profile(
        &mut self,
        feature: ModelFeature,
        image: bool,
        profile: &ModelCapabilityProfile,
        facts: &AvailabilityFacts,
    ) {
        if profile.validate().is_err() {
            push(&mut self.capture, BlockReason::CapabilityUnverified);
        }
        if image {
            self.check_image_profile(feature, profile);
        } else {
            self.check_text_profile(profile, facts);
        }
        if profile.structured_output != CapabilityKnowledge::Supported {
            push(&mut self.capture, BlockReason::CapabilityUnverified);
        }
    }
    fn check_image_profile(&mut self, feature: ModelFeature, profile: &ModelCapabilityProfile) {
        if profile.declared_images != CapabilityKnowledge::Supported {
            push(&mut self.capture, BlockReason::ImageInputUnsupported);
        }
        if !profile.adapter_images {
            push(&mut self.capture, BlockReason::AdapterUnsupported);
        }
        if profile.image_limits.is_none()
            || profile.context_tokens.is_none()
            || profile.output_tokens.is_none()
        {
            push(&mut self.capture, BlockReason::ImageLimitsUnknown);
        }
        if feature == ModelFeature::ScreenshotUnderstanding {
            // Functional by default: a route whose adapter and
            // documented model accept images may be used without a prior paid probe.
            // A probe that actually failed still blocks.
            if profile.image_probe.state == EvidenceState::Failed
                || profile.image_quality.state == EvidenceState::Failed
            {
                push(&mut self.capture, BlockReason::CapabilityUnverified);
            } else if profile.image_probe.state != EvidenceState::Passed
                || profile.image_quality.state != EvidenceState::Passed
            {
                self.experimental = true;
                self.warnings.push(
                    "Jargon hasn\u{2019}t tested this model on images. Check its answer.".into(),
                );
            }
        } else {
            self.experimental = true;
        }
    }
    fn check_text_profile(&mut self, profile: &ModelCapabilityProfile, facts: &AvailabilityFacts) {
        if profile.declared_text != CapabilityKnowledge::Supported {
            push(&mut self.capture, BlockReason::TextInputUnsupported);
        }
        if profile.context_tokens.is_none() || profile.output_tokens.is_none() {
            push(&mut self.capture, BlockReason::CapabilityUnverified);
        }
        if !profile.adapter_text {
            push(&mut self.capture, BlockReason::AdapterUnsupported);
        }
        if profile.text_probe.state == EvidenceState::Failed {
            push(&mut self.capture, BlockReason::CapabilityUnverified);
        }
        if profile.text_quality.state != EvidenceState::Passed
            || profile.text_probe.state != EvidenceState::Passed
        {
            if facts.experimental_text_requested {
                self.experimental = true;
                self.warnings.push("Experimental text review; connectivity and control selection do not prove model quality.".into());
            } else {
                push(&mut self.capture, BlockReason::ProfileUnqualified);
            }
        }
    }
    /// Route, connection and quota, which every model feature shares.
    fn check_connection(&mut self, facts: &AvailabilityFacts) {
        if !facts.route_allowed {
            push(&mut self.capture, BlockReason::RouteDisallowed);
        }
        match facts.connection {
            ConnectionState::Disconnected => push(&mut self.capture, BlockReason::Disconnected),
            ConnectionState::Expired => push(&mut self.capture, BlockReason::AuthenticationExpired),
            ConnectionState::Unavailable => push(&mut self.capture, BlockReason::ModelUnavailable),
            ConnectionState::Configured if facts.authentication == AuthenticationMethod::Local => {
                push(&mut self.capture, BlockReason::CapabilityUnverified)
            }
            ConnectionState::Configured => {
                self.experimental = true;
                self.warnings.push(
                    "Credential configured; provider authentication has not been verified.".into(),
                );
            }
            ConnectionState::Connected => {}
        }
        if facts.quota == QuotaState::Unknown {
            self.warnings
                .push("Provider quota is unknown; no available credit is claimed.".into());
        }
        if facts.quota == QuotaState::Exhausted {
            push(&mut self.capture, BlockReason::QuotaExhausted);
        }
    }
    /// What each feature adds on top of the model: permissions, scope and consent.
    fn check_feature(&mut self, feature: ModelFeature, image: bool, facts: &AvailabilityFacts) {
        match feature {
            ModelFeature::TextRewrite => {}
            ModelFeature::SelectedTextReply => {
                if !facts.accessibility_allowed {
                    push(&mut self.capture, BlockReason::PermissionMissing);
                    push(&mut self.dispatch, BlockReason::PermissionMissing);
                }
                if !facts.source_scope_allowed {
                    push(&mut self.capture, BlockReason::SourceScopeMissing);
                    push(&mut self.dispatch, BlockReason::SourceScopeMissing);
                }
            }
            ModelFeature::ScreenshotUnderstanding => {
                if !facts.screen_recording_allowed {
                    push(&mut self.capture, BlockReason::PermissionMissing);
                    push(&mut self.dispatch, BlockReason::PermissionMissing);
                }
                if !facts.source_scope_allowed {
                    push(&mut self.capture, BlockReason::SourceScopeMissing);
                    push(&mut self.dispatch, BlockReason::SourceScopeMissing);
                }
                if !facts.local_preview_requested && !facts.image_consent {
                    push(&mut self.capture, BlockReason::ImageConsentMissing);
                }
                if !facts.image_consent {
                    push(&mut self.dispatch, BlockReason::ImageConsentMissing);
                }
                if !facts.preview_confirmed {
                    push(&mut self.dispatch, BlockReason::PreviewConfirmationMissing);
                }
            }
            ModelFeature::SyntheticImageProbe => {
                if !facts.synthetic_probe_authorized {
                    push(&mut self.dispatch, BlockReason::ProbeAuthorizationMissing);
                }
                if !facts.image_consent {
                    push(&mut self.dispatch, BlockReason::ImageConsentMissing);
                }
            }
            _ => {}
        }
        if facts.authentication != AuthenticationMethod::Local && !image && !facts.text_consent {
            push(&mut self.dispatch, BlockReason::TextConsentMissing);
        }
    }
    fn finish(
        self,
        feature: ModelFeature,
        profile: Option<&ModelCapabilityProfile>,
    ) -> FeatureAvailability {
        let capture_allowed = matches!(
            feature,
            ModelFeature::SelectedTextReply | ModelFeature::ScreenshotUnderstanding
        ) && self.capture.is_empty();
        let dispatch_allowed = self.dispatch.is_empty();
        let mut reasons = self.capture.clone();
        for r in &self.dispatch {
            push(&mut reasons, *r);
        }
        let mut actions = vec![];
        for r in reasons {
            let action = repair(feature, r).to_string();
            if !actions.contains(&action) {
                actions.push(action);
            }
        }
        FeatureAvailability {
            feature,
            profile_id: profile.map(|p| p.id.clone()),
            profile_revision: profile.map(|p| p.revision),
            state: if dispatch_allowed {
                if self.experimental {
                    FeatureState::Experimental
                } else {
                    FeatureState::Available
                }
            } else {
                FeatureState::Unavailable
            },
            capture_allowed,
            dispatch_allowed,
            capture_reasons: self.capture,
            dispatch_reasons: self.dispatch,
            repair_actions: actions,
            warnings: self.warnings,
        }
    }
}
/// A native-only stage permit. Caller must hold the lifecycle authority lock
/// through revalidation and its bounded capture/dispatch admission operation.
pub struct FrozenFeaturePermit {
    feature: ModelFeature,
    stage: FeatureStage,
    profile: Option<ModelCapabilityProfile>,
    facts: AvailabilityFacts,
}
impl FrozenFeaturePermit {
    pub fn admit(
        feature: ModelFeature,
        stage: FeatureStage,
        profile: Option<&ModelCapabilityProfile>,
        facts: &AvailabilityFacts,
    ) -> Result<Self, Box<FeatureAvailability>> {
        let decision = evaluate_feature(feature, profile, facts);
        if match stage {
            FeatureStage::Capture => decision.capture_allowed,
            FeatureStage::Dispatch => decision.dispatch_allowed,
        } {
            Ok(Self {
                feature,
                stage,
                profile: profile.cloned(),
                facts: facts.clone(),
            })
        } else {
            Err(Box::new(decision))
        }
    }
    pub fn run<T>(
        &self,
        profile: Option<&ModelCapabilityProfile>,
        facts: &AvailabilityFacts,
        effect: impl FnOnce() -> T,
    ) -> Result<T, Box<FeatureAvailability>> {
        let mut decision = evaluate_feature(self.feature, profile, facts);
        if self.profile.as_ref() != profile || &self.facts != facts {
            push(
                &mut decision.capture_reasons,
                BlockReason::CapabilityChanged,
            );
            push(
                &mut decision.dispatch_reasons,
                BlockReason::CapabilityChanged,
            );
            decision.capture_allowed = false;
            decision.dispatch_allowed = false;
            decision.state = FeatureState::Unavailable;
            decision
                .repair_actions
                .push(repair(self.feature, BlockReason::CapabilityChanged).into());
            return Err(Box::new(decision));
        }
        if match self.stage {
            FeatureStage::Capture => decision.capture_allowed,
            FeatureStage::Dispatch => decision.dispatch_allowed,
        } {
            Ok(effect())
        } else {
            Err(Box::new(decision))
        }
    }
}
#[derive(Default, Clone, Serialize, Deserialize, JsonSchema, TS)]
#[serde(deny_unknown_fields)]
pub struct ModelCapabilityCatalog {
    pub revision: u32,
    pub profiles: Vec<ModelCapabilityProfile>,
}
impl ModelCapabilityCatalog {
    /// The profile as this catalog describes it, without storing anything: one the catalog
    /// does not hold starts at revision 1, an unchanged one keeps its stored revision, and a
    /// changed one takes the next revision with its evidence cleared when its binding or
    /// declarations changed.
    pub fn resolve(
        &self,
        mut profile: ModelCapabilityProfile,
    ) -> Result<ModelCapabilityProfile, String> {
        let Some(existing) = self.profiles.iter().find(|p| p.id == profile.id) else {
            profile.revision = 1;
            profile.validate()?;
            return Ok(profile);
        };
        profile.revision = existing.revision;
        if *existing == profile {
            return Ok(profile);
        }
        // Evidence belongs to an exact route, model, adapter and protocol.
        // Rebinding first clears it; a later native qualification may add new evidence.
        if profile.binding != existing.binding
            || profile.adapter_text != existing.adapter_text
            || profile.adapter_images != existing.adapter_images
            || profile.output_protocol_revision != existing.output_protocol_revision
            || profile.image_limits != existing.image_limits
            || profile.declared_text != existing.declared_text
            || profile.declared_images != existing.declared_images
            || profile.structured_output != existing.structured_output
            || profile.context_tokens != existing.context_tokens
            || profile.output_tokens != existing.output_tokens
        {
            profile.text_probe = CapabilityEvidence::default();
            profile.image_probe = CapabilityEvidence::default();
            profile.text_quality = CapabilityEvidence::default();
            profile.image_quality = CapabilityEvidence::default();
        }
        profile.revision = existing
            .revision
            .checked_add(1)
            .ok_or("Capability revision exhausted.")?;
        profile.validate()?;
        Ok(profile)
    }
}
/// The stored capability catalog is read-only to the app: nothing here writes it. Profiles
/// are resolved against it on every read, so a stored profile's evidence and revision carry
/// over, and a changed binding or declaration is never covered by old evidence.
pub struct ModelCapabilityRepository;
impl ModelCapabilityRepository {
    pub fn load(vault: &Vault) -> Result<ModelCapabilityCatalog, String> {
        let Some(doc) = vault
            .get_document(DocumentKind::ConnectionProfile, DOCUMENT)
            .map_err(|e| e.to_string())?
        else {
            return Ok(ModelCapabilityCatalog::default());
        };
        if doc.schema_version != 1 {
            return Err("Unsupported capability catalog.".into());
        }
        let catalog: ModelCapabilityCatalog =
            serde_json::from_value(doc.value).map_err(|_| "Invalid capability catalog.")?;
        if u64::from(catalog.revision) != doc.revision || catalog.profiles.len() > 32 {
            return Err("Invalid capability catalog revision or size.".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for profile in &catalog.profiles {
            profile.validate()?;
            if !ids.insert(&profile.id) {
                return Err("Duplicate capability profile.".into());
            }
        }
        Ok(catalog)
    }
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct ModelAvailabilitySnapshot {
    pub speech_model: Option<String>,
    pub text_profile: Option<ModelCapabilityProfile>,
    pub vision_profile: Option<ModelCapabilityProfile>,
    pub connection: ConnectionState,
    pub quota: QuotaState,
    pub features: Vec<FeatureAvailability>,
}
#[derive(Deserialize, Serialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum ModelAvailabilityCommand {
    Get {},
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> ModelCapabilityProfile {
        ModelCapabilityProfile::text_adapter(
            "text".into(),
            ModelBinding {
                connection_id: "direct".into(),
                origin: "https://api.example.com".into(),
                model_id: "literal-model".into(),
                model_revision: None,
                route_revision: "r1".into(),
                adapter_revision: "a1".into(),
            },
            CapabilityKnowledge::Supported,
            8192,
            1024,
        )
    }
    fn facts() -> AvailabilityFacts {
        AvailabilityFacts {
            session_generation: 1,
            connection: ConnectionState::Connected,
            authentication: AuthenticationMethod::ApiKey,
            quota: QuotaState::Unknown,
            speech_installed: true,
            microphone_allowed: true,
            route_allowed: true,
            policy_revision: 1,
            permission_revision: 1,
            consent_revision: 1,
            accessibility_allowed: true,
            screen_recording_allowed: true,
            source_scope_allowed: true,
            text_consent: true,
            image_consent: true,
            preview_confirmed: true,
            local_preview_requested: true,
            experimental_text_requested: true,
            synthetic_probe_authorized: false,
        }
    }
    fn passed() -> CapabilityEvidence {
        CapabilityEvidence {
            state: EvidenceState::Passed,
            reference: Some("fixture-only".into()),
            recorded_at: Some("2026-09-20".into()),
        }
    }
    fn vision() -> ModelCapabilityProfile {
        let mut p = profile();
        p.adapter_images = true;
        p.image_probe = passed();
        p.image_quality = passed();
        p.image_limits = Some(ImageCapabilityLimits {
            mime_types: vec!["image/png".into()],
            max_images: 1,
            max_bytes: 4 * 1024 * 1024,
            max_edge: 2048,
            max_pixels: 2_000_000,
            max_wire_bytes: 6 * 1024 * 1024,
            estimator_revision: "fixture1".into(),
            preprocessing_revision: "fixture1".into(),
        });
        p
    }
    #[test]
    fn declared_images_do_not_grant_capture() {
        let p = profile();
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &facts());
        assert!(!d.capture_allowed);
        assert!(!d.dispatch_allowed);
        assert!(d.capture_reasons.contains(&BlockReason::AdapterUnsupported));
        // The one remedy names what the user can do about it.
        assert!(d
            .repair_actions
            .iter()
            .any(|a| a.contains("vision-capable provider") && a.contains("Providers")));
    }
    /// Functional by default: a route that really accepts images works without a
    /// prior paid probe, is labelled untested, and a probe that failed still blocks.
    #[test]
    fn image_capable_route_works_untested_but_a_failed_probe_blocks() {
        let mut p = vision();
        p.image_probe = CapabilityEvidence::default();
        p.image_quality = CapabilityEvidence::default();
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &facts());
        assert!(d.capture_allowed && d.dispatch_allowed);
        assert_eq!(d.state, FeatureState::Experimental);
        assert!(d
            .warnings
            .iter()
            .any(|w| w.contains("hasn\u{2019}t tested")));
        p.image_probe.state = EvidenceState::Failed;
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &facts());
        assert!(!d.capture_allowed && !d.dispatch_allowed);
    }
    /// The image never leaves without both consents and the user's review of it.
    #[test]
    fn screenshot_is_never_sent_without_image_consent_and_review() {
        let p = vision();
        for (consent, reviewed) in [(false, true), (true, false), (false, false)] {
            let mut f = facts();
            f.image_consent = consent;
            f.preview_confirmed = reviewed;
            let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f);
            assert!(!d.dispatch_allowed, "{consent} {reviewed}");
            assert!(FrozenFeaturePermit::admit(
                ModelFeature::ScreenshotUnderstanding,
                FeatureStage::Dispatch,
                Some(&p),
                &f
            )
            .is_err());
        }
        let mut f = facts();
        f.screen_recording_allowed = false;
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f);
        assert!(!d.capture_allowed);
        assert!(d
            .repair_actions
            .iter()
            .any(|a| a.contains("Screen Recording")));
    }
    /// Screen text needs Accessibility and an in-scope source; each refusal carries
    /// a remedy the user can act on.
    #[test]
    fn selected_text_needs_accessibility_and_names_the_remedy() {
        let p = profile();
        let mut f = facts();
        assert!(evaluate_feature(ModelFeature::SelectedTextReply, Some(&p), &f).capture_allowed);
        f.accessibility_allowed = false;
        let d = evaluate_feature(ModelFeature::SelectedTextReply, Some(&p), &f);
        assert!(!d.capture_allowed && !d.dispatch_allowed);
        assert!(d.repair_actions.iter().any(|a| a.contains("Accessibility")));
        let mut f = facts();
        f.text_consent = false;
        let d = evaluate_feature(ModelFeature::SelectedTextReply, Some(&p), &f);
        assert!(!d.dispatch_allowed);
        assert!(d.repair_actions.iter().any(|a| a.contains("text sharing")));
    }
    #[test]
    fn text_is_explicit_experimental_without_quality_claim() {
        let p = profile();
        let mut f = facts();
        let d = evaluate_feature(ModelFeature::TextRewrite, Some(&p), &f);
        assert_eq!(d.state, FeatureState::Experimental);
        assert!(d.dispatch_allowed);
        assert_eq!(p.text_quality.state, EvidenceState::Unknown);
        f.experimental_text_requested = false;
        assert!(!evaluate_feature(ModelFeature::TextRewrite, Some(&p), &f).dispatch_allowed);
    }
    #[test]
    fn quota_unknown_warns_and_exhausted_blocks() {
        let p = profile();
        let mut f = facts();
        assert!(evaluate_feature(ModelFeature::TextRewrite, Some(&p), &f)
            .warnings
            .iter()
            .any(|s| s.contains("quota is unknown")));
        f.quota = QuotaState::Exhausted;
        assert!(!evaluate_feature(ModelFeature::TextRewrite, Some(&p), &f).dispatch_allowed);
    }
    #[test]
    fn preview_capture_and_egress_are_separate() {
        let p = vision();
        let mut f = facts();
        f.image_consent = false;
        f.preview_confirmed = false;
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f);
        assert!(d.capture_allowed);
        assert!(!d.dispatch_allowed);
        f.local_preview_requested = false;
        assert!(
            !evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f).capture_allowed
        );
    }
    #[test]
    fn synthetic_test_requires_usage_authorization_and_never_captures() {
        let mut p = vision();
        p.image_probe = CapabilityEvidence::default();
        p.image_quality = CapabilityEvidence::default();
        let mut f = facts();
        let d = evaluate_feature(ModelFeature::SyntheticImageProbe, Some(&p), &f);
        assert!(!d.capture_allowed);
        assert!(!d.dispatch_allowed);
        f.synthetic_probe_authorized = true;
        let d = evaluate_feature(ModelFeature::SyntheticImageProbe, Some(&p), &f);
        assert!(!d.capture_allowed);
        assert!(d.dispatch_allowed);
        assert_eq!(d.state, FeatureState::Experimental);
    }
    /// A stored but not yet exercised key behaves for screenshots as it does for
    /// text: usable, labelled unverified. A disconnected route is refused.
    #[test]
    fn configured_credentials_are_usable_but_flagged_and_disconnected_is_refused() {
        let p = vision();
        let mut f = facts();
        f.connection = ConnectionState::Configured;
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f);
        assert!(d.capture_allowed && d.dispatch_allowed);
        assert_eq!(d.state, FeatureState::Experimental);
        f.connection = ConnectionState::Disconnected;
        let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f);
        assert!(!d.capture_allowed && !d.dispatch_allowed);
    }
    #[test]
    fn dictation_and_exact_expansion_ignore_remote_failure() {
        let mut f = facts();
        f.connection = ConnectionState::Expired;
        f.quota = QuotaState::Exhausted;
        f.route_allowed = false;
        assert!(evaluate_feature(ModelFeature::Dictation, None, &f).capture_allowed);
        assert_eq!(
            evaluate_feature(ModelFeature::ExactExpansion, None, &f).state,
            FeatureState::Available
        );
    }
    #[test]
    fn revoked_authority_prevents_effect() {
        let p = vision();
        let f = facts();
        let permit = FrozenFeaturePermit::admit(
            ModelFeature::ScreenshotUnderstanding,
            FeatureStage::Capture,
            Some(&p),
            &f,
        )
        .unwrap();
        let mut changes = vec![];
        let mut changed = f.clone();
        changed.consent_revision += 1;
        changes.push(changed);
        let mut changed = f.clone();
        changed.permission_revision += 1;
        changes.push(changed);
        let mut changed = f.clone();
        changed.policy_revision += 1;
        changes.push(changed);
        let mut changed = f.clone();
        changed.connection = ConnectionState::Disconnected;
        changes.push(changed);
        for changed in changes {
            assert!(permit
                .run(Some(&p), &changed, || panic!("capture must not run"))
                .is_err());
        }
        let mut changed = p.clone();
        changed.binding.route_revision = "r2".into();
        assert!(permit
            .run(Some(&changed), &f, || panic!("capture must not run"))
            .is_err());
        assert_eq!(permit.run(Some(&p), &f, || 7).unwrap(), 7);
    }
    #[test]
    fn image_admission_failure_table() {
        let p = vision();
        for reason in [
            BlockReason::PermissionMissing,
            BlockReason::SourceScopeMissing,
            BlockReason::RouteDisallowed,
            BlockReason::QuotaExhausted,
        ] {
            let mut f = facts();
            match reason {
                BlockReason::PermissionMissing => f.screen_recording_allowed = false,
                BlockReason::SourceScopeMissing => f.source_scope_allowed = false,
                BlockReason::RouteDisallowed => f.route_allowed = false,
                BlockReason::QuotaExhausted => f.quota = QuotaState::Exhausted,
                _ => unreachable!(),
            };
            let d = evaluate_feature(ModelFeature::ScreenshotUnderstanding, Some(&p), &f);
            assert!(!d.capture_allowed);
            assert!(!d.dispatch_allowed);
            assert!(d.capture_reasons.contains(&reason));
        }
    }
    fn stored_catalog(profiles: Vec<ModelCapabilityProfile>) -> (tempfile::TempDir, Vault) {
        use jargon_vault::{DocumentChange, KeyStore, VaultKey, VaultResult};
        use std::cell::RefCell;
        #[derive(Default)]
        struct Keys(RefCell<Option<VaultKey>>);
        impl KeyStore for Keys {
            fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
                Ok(self.0.borrow().clone())
            }
            fn insert(&self, _: &str, k: &VaultKey) -> VaultResult<()> {
                *self.0.borrow_mut() = Some(k.clone());
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("capabilities");
        let id = uuid::Uuid::new_v4().to_string();
        let keys = Keys::default();
        let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
        let catalog = ModelCapabilityCatalog {
            revision: 1,
            profiles,
        };
        vault
            .apply_documents(&[DocumentChange::Put {
                kind: DocumentKind::ConnectionProfile,
                id: DOCUMENT.into(),
                expected_revision: None,
                schema_version: 1,
                value: serde_json::to_value(&catalog).unwrap(),
            }])
            .unwrap();
        drop(vault);
        let vault = Vault::open(&path, &id, &keys).unwrap();
        (dir, vault)
    }
    #[test]
    fn a_stored_profile_reopens_and_a_changed_binding_takes_a_new_revision_without_evidence() {
        let mut stored = profile();
        stored.revision = 1;
        stored.text_quality = passed();
        stored.image_quality = passed();
        let (_dir, vault) = stored_catalog(vec![stored.clone()]);
        let catalog = ModelCapabilityRepository::load(&vault).unwrap();
        assert_eq!(catalog.revision, 1);
        assert_eq!(catalog.profiles, vec![stored.clone()]);
        assert_eq!(catalog.resolve(stored.clone()).unwrap(), stored);
        let mut fresh = profile();
        fresh.id = "another".into();
        assert_eq!(catalog.resolve(fresh).unwrap().revision, 1);
        let mut changed = stored.clone();
        changed.binding.route_revision = "route2".into();
        let resolved = catalog.resolve(changed).unwrap();
        assert_eq!(resolved.revision, 2);
        assert_eq!(resolved.binding.route_revision, "route2");
        assert_eq!(resolved.image_quality.state, EvidenceState::Unknown);
        assert_eq!(resolved.text_quality.state, EvidenceState::Unknown);
        // Resolving stores nothing.
        assert_eq!(
            ModelCapabilityRepository::load(&vault).unwrap().profiles,
            vec![stored]
        );
        assert!(serde_json::from_value::<ModelAvailabilityCommand>(
            serde_json::json!({"kind":"register","quality":"passed"})
        )
        .is_err());
    }
    #[test]
    fn changed_capability_declarations_and_budgets_clear_stored_evidence() {
        for field in 0..5 {
            let mut verified = vision();
            verified.revision = 1;
            verified.text_probe = passed();
            verified.text_quality = passed();
            let (_dir, vault) = stored_catalog(vec![verified.clone()]);
            let catalog = ModelCapabilityRepository::load(&vault).unwrap();
            assert_eq!(catalog.resolve(verified.clone()).unwrap(), verified);
            let mut changed = verified.clone();
            match field {
                0 => changed.declared_text = CapabilityKnowledge::Unsupported,
                1 => changed.declared_images = CapabilityKnowledge::Unknown,
                2 => changed.structured_output = CapabilityKnowledge::Unsupported,
                3 => changed.context_tokens = Some(4096),
                4 => changed.output_tokens = Some(512),
                _ => unreachable!(),
            }
            let p = catalog.resolve(changed).unwrap();
            assert_eq!(p.revision, 2);
            for e in [
                &p.text_probe,
                &p.image_probe,
                &p.text_quality,
                &p.image_quality,
            ] {
                assert_eq!(e.state, EvidenceState::Unknown);
            }
        }
    }
    #[test]
    fn unknown_text_budget_never_admits_transport() {
        for qualified in [false, true] {
            for missing_context in [false, true] {
                let mut p = profile();
                if qualified {
                    p.text_probe = passed();
                    p.text_quality = passed();
                }
                if missing_context {
                    p.context_tokens = None;
                } else {
                    p.output_tokens = None;
                }
                let d = evaluate_feature(ModelFeature::TextRewrite, Some(&p), &facts());
                assert!(!d.dispatch_allowed);
                assert!(d
                    .dispatch_reasons
                    .contains(&BlockReason::CapabilityUnverified));
            }
        }
    }
}
