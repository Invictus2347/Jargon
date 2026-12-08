use jargon_bundled_rewrite::{
    MeaningCommand, MeaningError, MeaningModelState, MeaningModelStatus, MeaningSnapshot,
};
use jargon_capabilities::{
    ArgumentField, CapabilityAvailability, CapabilityDescriptorV1, CapabilityFact, CapabilityKind,
    CapabilityManifestV1, CapabilityProvenance, CapabilityRow, CapabilityScope, CatalogPreview,
    DestinationAdapter, DestinationSetup, DestinationView, FactEvidence, GrammarKind,
    GrammarMetadata, ManualCapability, RegistryCommand, RegistryError, RegistryView, SourceMethod,
};
use jargon_compose::IntentSource;
use jargon_compose::{
    Addition, AdditionCategory, AdditionSpan, CapabilitySuggestion, ChangeCategory, Choice,
    CustomRole, EffectiveStyle, Identity, Level, MappingRef, ModelResultV1, PolicyStamp,
    ResolvedPerspective, ReviewReceipt, RuleRef, RuleSource, UnavailableReason, UnchangedReason,
};
use jargon_compose::{
    DestinationContext, DestinationFieldKind, DestinationSurface, ReplyGrounding,
    ReplyGroundingSource, ReplyMessageSelection, ReplySourceKind, ReplyStance,
    ReplyStanceProvenance, ReplyTargetBasis, ReplyTargetMessage, ReplyTaskData,
    ThreadExcerptMessage, ThreadParticipant,
};
use jargon_compose::{Format, Intent, Length, Tone};
use jargon_compose::{ImageEvidenceV2, ImageReplyTask};
use jargon_domain::composition_contract::{
    CompositionCommand, CompositionInput, CompositionPhase, CompositionView, LocalProtocol,
    LocalRuntimeId, RemoteFailure, RemotePreview, ReviewData,
};
use jargon_domain::composition_request::ComposeOptions;
use jargon_domain::diagnostics::{
    DiagnosticBundle, DiagnosticEvent, DiagnosticLengthBucket, DiagnosticManifest,
    DiagnosticModelVersion, DiagnosticOutcome, DiagnosticStage, DiagnosticVersions,
    DiagnosticsCommand, DiagnosticsSnapshot, ExportPreview, SupportRecipe,
};
use jargon_domain::dictation::*;
use jargon_domain::history_contract::{
    HistoryCommand, HistoryEffect, HistoryReply, HistorySelection,
};
use jargon_domain::image_context::{ImageError, ImagePreview, PixelCrop, Rect};
use jargon_domain::invocation_context::{
    InvocationApproval, InvocationCommand, InvocationError, InvocationPhase, InvocationReceipt,
    InvocationReview, InvocationView,
};
use jargon_domain::invocation_contract::{
    InvocationHostCommand, InvocationHostView, InvocationSkillReview,
};
use jargon_domain::model_capabilities::{
    AuthenticationMethod, AvailabilityFacts, BlockReason, CapabilityEvidence, CapabilityKnowledge,
    ConnectionState, EvidenceState, FeatureAvailability, FeatureStage, FeatureState,
    ImageCapabilityLimits, ModelAvailabilityCommand, ModelAvailabilitySnapshot, ModelBinding,
    ModelCapabilityCatalog, ModelCapabilityProfile, ModelFeature, QuotaState,
};
use jargon_domain::ocr_context::{OcrCommand, OcrError, OcrPhase, OcrPreview, OcrRegion, OcrView};
use jargon_domain::ocr_contract::OcrHostView;
use jargon_domain::output::{OutputCommand, OutputView};
use jargon_domain::preparation::{
    PreparationCandidate, PreparationCommand, PreparationMode, PreparationPlan, PreparationStatus,
    PreparationView,
};
use jargon_domain::recognition_controls::{
    CleanupPreview, RecognitionCommand, RecognitionConfig, RecognitionHint, RecognitionReceipt,
    RecognitionReply, RecognitionSnapshot,
};
use jargon_domain::reply::{ReplyCommand, ReplyHostView, ReplyPhase, ReplySourceView, ReplyView};
use jargon_domain::screenshot::{ImageGrant, ScreenshotCommand, ScreenshotView};
use jargon_domain::selection_context::{
    SelectionConnection, SelectionContextCommand, SelectionContextPhase, SelectionContextView,
    SelectionHostCommand, SelectionHostView,
};
use jargon_domain::session_entry::ModeEntry;
use jargon_domain::style_profiles::{
    ProfileCommand, ProfileDraft, ProfileReceipt, ProfileReply, ProfileScope, ProfileSnapshot,
    ProfileValues, ProfileVersion, ResolvedProfile,
};
use jargon_domain::update_recovery::{
    StoreKind, StoreUpgrade, UpdateCommand, UpdateError, UpdatePhase, UpdatePreview, UpdateView,
};
use jargon_domain::window_context::{
    WindowContextCommand, WindowContextPhase, WindowContextView, WindowHostCommand, WindowHostView,
};
use jargon_domain::*;
use jargon_insertion::selection_context::{
    SelectionBounds, SelectionContextPreview, SelectionError,
};
use jargon_insertion::window_context::{
    SourceProofV1, WindowBounds, WindowContextPreview, WindowError,
};
use jargon_insertion::{
    AdapterId, DestinationSummary, InsertionReceipt, Outcome, Reason, SelectionPreview, Strategy,
    Verification,
};
use jargon_vault::history::{
    HistoryListEntry, HistoryPage, HistoryRecord, HistoryRetention, HistoryRevisionIdentity,
    HistoryRevisionKind, HistorySource, HistoryStatus, HistorySummary,
};
use jargon_vault::{
    AutoSend, ContextualSource, EnhancementLevel, Mode, Perspective, Preferences, ShortcutBehavior,
    StyleRule,
};
use schemars::schema_for;
use std::{
    fs,
    path::{Path, PathBuf},
};
use ts_rs::TS;
/// Where generated contracts go, and whether they are only checked against what is there.
struct Output {
    root: PathBuf,
    check: bool,
    types: String,
}
fn artifact(path: &Path, contents: &str, check: bool) -> std::io::Result<()> {
    if check {
        if fs::read_to_string(path).ok().as_deref() != Some(contents) {
            eprintln!("Generated contract drift: {}. Run bun run contracts:generate and review the change.",path.display());
            std::process::exit(1);
        }
        Ok(())
    } else {
        fs::write(path, contents)
    }
}
macro_rules! generate { ($out:ident; $($ty:ty),* $(,)?)=>{$(
    $out.types.push_str("export "); $out.types.push_str(&<$ty>::decl()); $out.types.push('\n');
    let json=serde_json::to_string_pretty(&schema_for!($ty))?+"\n";
    artifact(&$out.root.join(format!("contracts/{}.schema.json",stringify!($ty))),&json,$out.check)?;
)*}; }
fn generate_first(out: &mut Output) -> Result<(), Box<dyn std::error::Error>> {
    generate!(
        out;
        ModeEntry,
        ImageEvidenceV2,
        ImageReplyTask,
        ImagePreview,
        ImageError,
        PixelCrop,
        Rect,
        ImageGrant,
        OcrHostView,
        OcrView,
        OcrCommand,
        OcrError,
        OcrPhase,
        OcrRegion,
        OcrPreview,
        ScreenshotView,
        ScreenshotCommand,
        UpdateCommand,
        UpdateView,
        UpdatePreview,
        UpdatePhase,
        UpdateError,
        StoreUpgrade,
        StoreKind,
        DiagnosticStage,
        DiagnosticOutcome,
        DiagnosticLengthBucket,
        DiagnosticVersions,
        DiagnosticModelVersion,
        DiagnosticEvent,
        DiagnosticManifest,
        DiagnosticBundle,
        ExportPreview,
        DiagnosticsSnapshot,
        SupportRecipe,
        DiagnosticsCommand,
        ReplyTaskData,
        DestinationContext,
        DestinationFieldKind,
        DestinationSurface,
        ReplyGrounding,
        ReplyGroundingSource,
        ReplyTargetBasis,
        ReplyTargetMessage,
        ThreadParticipant,
        ThreadExcerptMessage,
        ReplyStance,
        ReplySourceKind,
        ReplyMessageSelection,
        ReplyStanceProvenance,
        ReplyPhase,
        ReplySourceView,
        ReplyView,
        ReplyHostView,
        ReplyCommand,
        CapabilityKnowledge,
        EvidenceState,
        ConnectionState,
        AuthenticationMethod,
        QuotaState,
        ModelFeature,
        FeatureStage,
        FeatureState,
        BlockReason,
        ModelBinding,
        CapabilityEvidence,
        ImageCapabilityLimits,
        ModelCapabilityProfile,
        AvailabilityFacts,
        FeatureAvailability,
        ModelCapabilityCatalog,
        ModelAvailabilitySnapshot,
        ModelAvailabilityCommand,
        ProfileScope,
        ProfileValues,
        ProfileDraft,
        ProfileVersion,
        ProfileSnapshot,
        PreparationMode,
        PreparationStatus,
        PreparationCandidate,
        PreparationPlan,
        PreparationView,
        PreparationCommand,
        ProfileCommand,
        ProfileReceipt,
        ResolvedProfile,
        ProfileReply,
        IntentSource,
        RegistryError,
        DestinationAdapter,
        CapabilityScope,
        CapabilityKind,
        SourceMethod,
        CapabilityProvenance,
        GrammarKind,
        GrammarMetadata,
        ArgumentField,
        CapabilityDescriptorV1,
        CapabilityFact,
        FactEvidence,
        CapabilityAvailability,
        CapabilityRow,
        DestinationSetup,
        DestinationView,
        ManualCapability,
        CapabilityManifestV1,
        CatalogPreview,
        RegistryView,
        RegistryCommand,
        SelectionConnection,
        WindowContextCommand,
        WindowContextPhase,
        WindowContextView,
        WindowHostCommand,
        WindowHostView,
    );
    Ok(())
}
fn generate_second(out: &mut Output) -> Result<(), Box<dyn std::error::Error>> {
    generate!(
        out;
        SourceProofV1,
        WindowBounds,
        WindowContextPreview,
        WindowError,
        SelectionHostCommand,
        SelectionHostView,
        SelectionContextCommand,
        SelectionContextView,
        SelectionContextPhase,
        SelectionContextPreview,
        SelectionBounds,
        SelectionError,
        SchemaVersion,
        PracticePhase,
        SessionKey,
        OriginalSource,
        OriginalV1,
        SessionSnapshotV1,
        PracticeCommandV1,
        CommandEnvelopeV1,
        ErrorCode,
        ApiError,
        ApiResponseV1,
        EventKind,
        LifecycleEventV1,
        DictationPhase,
        DictationSource,
        DictationKey,
        DictationFault,
        DictationSnapshot,
        MappingSummary,
        DictationCommand,
        DictationEnvelope,
        DictationReply,
        CaptureMeter,
        Preferences,
        AutoSend,
        Mode,
        EnhancementLevel,
        Perspective,
        CustomRole,
        ShortcutBehavior,
        ContextualSource,
        InvocationCommand,
        InvocationPhase,
        InvocationError,
        InvocationApproval,
        InvocationReceipt,
        InvocationReview,
        InvocationView,
        InvocationSkillReview,
        InvocationHostCommand,
        InvocationHostView,
        StyleRule,
        RecognitionHint,
        RecognitionConfig,
        RecognitionSnapshot,
        RecognitionReceipt,
        CleanupPreview,
        RecognitionCommand,
        RecognitionReply,
        HistoryCommand,
        HistoryReply,
        HistorySelection,
        HistoryEffect,
        HistoryPage,
        HistoryRecord,
        HistoryRevisionIdentity,
        HistoryStatus,
        HistorySummary,
        HistoryListEntry,
        HistorySource,
        HistoryRevisionKind,
        HistoryRetention,
        ComposeOptions,
        CompositionCommand,
        LocalProtocol,
        LocalRuntimeId,
        CompositionPhase,
        CompositionInput,
        CompositionView,
        RemotePreview,
        RemoteFailure,
        ReviewData,
        Identity,
        PolicyStamp,
        ReviewReceipt,
        AdditionSpan,
        Level,
        ResolvedPerspective,
        RuleSource,
        RuleRef,
        EffectiveStyle,
        MappingRef,
        ModelResultV1,
        ChangeCategory,
        Addition,
        AdditionCategory,
        CapabilitySuggestion,
        Choice,
        UnchangedReason,
        UnavailableReason,
        Intent,
        Tone,
        Format,
        Length,
        OutputCommand,
        OutputView,
        DestinationSummary,
        SelectionPreview,
        InsertionReceipt,
        Outcome,
        Verification,
        AdapterId,
        Strategy,
        Reason,
        MeaningError,
        MeaningModelState,
        MeaningModelStatus,
        MeaningSnapshot,
        MeaningCommand,
    );
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let check = std::env::args().any(|arg| arg == "--check");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("the desktop app directory")?
        .to_path_buf();
    let mut out = Output {
        root,
        check,
        types: String::from(
            "// Generated from Rust. Do not edit; run bun run contracts:generate.\n",
        ),
    };
    generate_first(&mut out)?;
    generate_second(&mut out)?;
    artifact(
        &out.root.join("src/generated/contracts.ts"),
        &out.types,
        check,
    )?;
    println!(
        "{} Rust-authoritative TypeScript and native JSON schemas.",
        if check { "Verified" } else { "Generated" }
    );
    Ok(())
}
