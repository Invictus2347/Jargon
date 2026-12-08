// Generated from Rust. Do not edit; run bun run contracts:generate.
export type ModeEntry = "plain" | "prompt";
export type ImageEvidenceV2 = { image_id: string, mime: string, width: number, height: number, byte_count: number, preprocessing_revision: string, capability_profile_id: string, capability_profile_revision: number, consent_revision: number, };
export type ImageReplyTask = { image_id: string, user_response_instruction: string, stance: ReplyStance, custom_stance: string | null, 
/**
 * Native reading of the same window's text, when it was a mail thread and its text
 * travels beside the screenshot as `window_ax` evidence.
 */
grounding: ReplyGrounding | null, 
/**
 * Native reading of the focused field that will receive the result, when the paired
 * window text exposed it.
 */
destination: DestinationContext | null, };
export type ImagePreview = { image_id: string, session: DictationKey, width: number, height: number, byte_count: number, mime: string, crop_points: Rect, pixels_per_point_x: number, pixels_per_point_y: number, remaining_ms: number, source_app: string, preview_confirmed: boolean, };
export type ImageError = "unavailable" | "capability_denied" | "source_denied" | "source_changed" | "capture_failed" | "deadline" | "expired" | "cancelled" | "invalid_crop" | "image_too_large" | "preview_required" | "image_consent_required" | "identity_changed";
export type PixelCrop = { x: number, y: number, width: number, height: number, };
export type Rect = { x: number, y: number, width: number, height: number, };
export type ImageGrant = { image_id: string, profile_id: string, profile_revision: number, binding: ModelBinding, consent_revision: number, permission_revision: number, generation: number, };
export type OcrHostView = { snapshot: DictationSnapshot, view: OcrView, requested: boolean, armed: boolean, source_qualified: boolean, notice: string, };
export type OcrView = { phase: OcrPhase, preview: OcrPreview | null, error: OcrError | null, };
export type OcrCommand = { "kind": "get", session: DictationKey, } | { "kind": "capture", session: DictationKey, allow_local_ocr: boolean, } | { "kind": "select_regions", session: DictationKey, preview_id: string, region_ids: Array<number>, } | { "kind": "confirm", session: DictationKey, preview_id: string, } | { "kind": "omit", session: DictationKey, } | { "kind": "cancel", session: DictationKey, };
export type OcrError = "unavailable" | "consent_required" | "source_denied" | "source_changed" | "deadline" | "cancelled" | "no_text" | "recognition_failed" | "invalid_output" | "expired" | "preview_required" | "route_changed" | "identity_changed";
export type OcrPhase = "off" | "capturing" | "ready" | "expired" | "unavailable";
export type OcrRegion = { id: number, text: string, x: number, y: number, width: number, height: number, confidence: number, };
export type OcrPreview = { id: string, session: DictationKey, consent_revision: number, captured_at_unix_ms: number, remaining_ms: number, source_app: string, source_bounds: Rect, pixel_width: number, pixel_height: number, scale_x: number, scale_y: number, regions: Array<OcrRegion>, included_region_ids: Array<number>, truncated: boolean, confirmed: boolean, uncertainty_notice: string, };
export type ScreenshotView = { snapshot: DictationSnapshot, preview: ImagePreview | null, grant_proposal: ImageGrant | null, consent_granted: boolean, requested: boolean, notice: string, reply_stance: ReplyStance | null, };
export type ScreenshotCommand = { "kind": "get", session: DictationKey, } | { "kind": "preview_bytes", session: DictationKey, image_id: string, } | { "kind": "crop", session: DictationKey, image_id: string, crop: PixelCrop, } | { "kind": "confirm_preview", session: DictationKey, image_id: string, } | { "kind": "grant_image", session: DictationKey, grant: ImageGrant, } | { "kind": "set_reply_stance", session: DictationKey, stance: ReplyStance, custom: string | null, } | { "kind": "analyze", session: DictationKey, } | { "kind": "revoke", session: DictationKey, } | { "kind": "omit", session: DictationKey, };
export type UpdateCommand = { "kind": "get", } | { "kind": "stage_offline", } | { "kind": "prepare_checkpoint", token: string, } | { "kind": "apply", token: string, } | { "kind": "recover", token: string, } | { "kind": "cancel", };
export type UpdateView = { epoch: number, qualified: boolean, preview: UpdatePreview | null, notice: string, };
export type UpdatePreview = { token: string, version: string, build: number, phase: UpdatePhase, stores: Array<StoreUpgrade>, rollback_build: number, signed_manifest: boolean, app_identity_verified: boolean, notice: string, };
export type UpdatePhase = "staged" | "checkpointed" | "applying" | "awaiting_health" | "healthy" | "recovering" | "rolled_back";
export type UpdateError = "unavailable" | "invalid_manifest" | "wrong_origin" | "signature" | "identity" | "downgrade" | "incompatible_schema" | "hash_mismatch" | "unsafe_path" | "too_large" | "disk_full" | "cancelled" | "conflict" | "io" | "recovery_required" | "helper_rejected" | "store_unavailable";
export type StoreUpgrade = { kind: StoreKind, source_schema_min: number, source_schema_max: number, target_schema: number, };
export type StoreKind = "personal" | "history";
export type DiagnosticStage = "capture" | "asr" | "resolver" | "context" | "model_load" | "local_generation" | "remote_generation" | "review" | "insertion" | "invocation" | "update" | "storage";
export type DiagnosticOutcome = "succeeded" | "cancelled" | "permission_denied" | "model_unavailable" | "memory_pressure" | "provider_unavailable" | "target_changed" | "update_rejected" | "storage_unavailable" | "invalid_response" | "policy_denied" | "authentication" | "quota_exhausted" | "rate_limited" | "timed_out" | "failed" | "outcome_unknown";
export type DiagnosticLengthBucket = "empty" | "short" | "medium" | "long";
export type DiagnosticVersions = { app: [number, number, number], runtime_schema: number, model: DiagnosticModelVersion, policy: number, };
export type DiagnosticModelVersion = "none" | "unknown" | "whisper_base_en_ggml" | "parakeet_tdt06b_v3_int8" | "gpt41_mini20250414";
export type DiagnosticEvent = { request_id: string, at_ms: bigint, stage: DiagnosticStage, outcome: DiagnosticOutcome, duration_ms: number, item_count: number, length: DiagnosticLengthBucket, versions: DiagnosticVersions, };
export type DiagnosticManifest = { schema_version: number, event_count: number, oldest_ms: bigint | null, newest_ms: bigint | null, retention_days: number, contains_content: boolean, };
export type DiagnosticBundle = { manifest: DiagnosticManifest, events: Array<DiagnosticEvent>, };
export type ExportPreview = { id: string, exact_json: string, bytes: number, destination: string | null, destination_id: string | null, };
export type DiagnosticsSnapshot = { enabled: boolean, event_count: number, storage_error: boolean, preview: ExportPreview | null, recipes: Array<SupportRecipe>, };
export type SupportRecipe = { outcome: DiagnosticOutcome, instruction: string, };
export type DiagnosticsCommand = { "kind": "get", } | { "kind": "prepare", } | { "kind": "choose_destination", preview_id: string, } | { "kind": "confirm", preview_id: string, destination_id: string, } | { "kind": "cancel", } | { "kind": "clear", } | { "kind": "set_enabled", enabled: boolean, };
export type ReplyTaskData = { source_context_id: string, source_kind: ReplySourceKind, chosen_start: number, chosen_end: number, selection: ReplyMessageSelection, user_response_instruction: string, stance: ReplyStance, stance_provenance: ReplyStanceProvenance, custom_stance: string | null, 
/**
 * Structured reading of the source thread, present when the window was a mail thread.
 */
grounding: ReplyGrounding | null, 
/**
 * The focused field that will receive the result, when the window read exposed it.
 */
destination: DestinationContext | null, };
export type DestinationContext = { field_kind: DestinationFieldKind, surface: DestinationSurface, 
/**
 * Bundle identifier of the app that owns the field.
 */
app: string | null, 
/**
 * Accessible name or placeholder of the field, such as "Search".
 */
field_label: string | null, 
/**
 * False when the field's text could not be read; both text fields are then empty.
 */
field_readable: boolean, 
/**
 * False when the cursor position was not readable and is assumed to be at the end.
 */
caret_known: boolean, text_before_caret: string, text_after_caret: string, 
/**
 * True when the field holds more text before the part shown.
 */
before_clipped: boolean, 
/**
 * True when the field holds more text after the part shown.
 */
after_clipped: boolean, };
export type DestinationFieldKind = "search_box" | "single_line" | "multi_line" | "unknown";
export type DestinationSurface = "mail" | "chat" | "document" | "code" | "search" | "other";
export type ReplyGrounding = { source: ReplyGroundingSource, subject: string | null, 
/**
 * The signed-in account, when the window shows it.
 */
user: string | null, reply_target: ReplyTargetMessage, participants: Array<ThreadParticipant>, 
/**
 * Other messages that fit the size budget, oldest first, the target excluded.
 */
thread_excerpt: Array<ThreadExcerptMessage>, omitted_messages: number, 
/**
 * False when the window read was cut short, so newer messages may exist unseen.
 */
complete: boolean, };
export type ReplyGroundingSource = "gmail" | "mail_thread";
export type ReplyTargetBasis = "focused_message" | "reply_box" | "latest_message";
export type ReplyTargetMessage = { 
/**
 * 1-based position in the whole thread.
 */
index: number, total: number, basis: ReplyTargetBasis, sender_name: string | null, sender_email: string | null, sent: string | null, recipients: string | null, 
/**
 * True when the user wrote this message; the reply is then a follow-up, not an answer.
 */
from_user: boolean, 
/**
 * True when only a preview of the message was readable.
 */
collapsed: boolean, body: string, };
export type ThreadParticipant = { name: string | null, email: string | null, is_user: boolean, };
export type ThreadExcerptMessage = { index: number, sender_name: string | null, sender_email: string | null, sent: string | null, from_user: boolean, snippet: string, };
export type ReplyStance = "unspecified" | "accept" | "decline" | "noncommittal" | "custom";
export type ReplySourceKind = "message" | "email" | "chat" | "document" | "unknown";
export type ReplyMessageSelection = "user_selected_span" | "user_provided_single_message";
export type ReplyStanceProvenance = "explicit_user_choice";
export type ReplyPhase = "off" | "choose_source" | "choose_stance" | "ready" | "expired" | "unavailable";
export type ReplySourceView = { context_id: string, label: string, source_kind: ReplySourceKind, text: string, chosen_start: number | null, chosen_end: number | null, age_ms: number, method: string, };
export type ReplyView = { session: DictationKey, sequence: number, phase: ReplyPhase, source: ReplySourceView | null, stance: ReplyStance, custom_stance: string | null, notice: string, copy_only: boolean, };
export type ReplyHostView = { snapshot: DictationSnapshot, context: ReplyView, connection: SelectionConnection | null, consent_granted: boolean, native_source_available: boolean, };
export type ReplyCommand = { "kind": "get", session: DictationKey, } | { "kind": "grant", session: DictationKey, connection: SelectionConnection, } | { "kind": "revoke", session: DictationKey, } | { "kind": "set_manual_source", session: DictationKey, text: string, source_kind: ReplySourceKind, confirmed_single_message: boolean, } | { "kind": "choose_span", session: DictationKey, start: number, end: number, } | { "kind": "set_stance", session: DictationKey, stance: ReplyStance, custom: string | null, } | { "kind": "omit", session: DictationKey, };
export type CapabilityKnowledge = "unknown" | "supported" | "unsupported";
export type EvidenceState = "unknown" | "passed" | "failed";
export type ConnectionState = "disconnected" | "configured" | "connected" | "expired" | "unavailable";
export type AuthenticationMethod = "local" | "api_key" | "o_auth";
export type QuotaState = "unknown" | "available" | "exhausted" | "not_applicable";
export type ModelFeature = "dictation" | "exact_expansion" | "text_rewrite" | "selected_text_reply" | "screenshot_understanding" | "synthetic_image_probe";
export type FeatureStage = "capture" | "dispatch";
export type FeatureState = "available" | "experimental" | "unavailable";
export type BlockReason = "no_model" | "text_input_unsupported" | "image_input_unsupported" | "adapter_unsupported" | "capability_unverified" | "profile_unqualified" | "disconnected" | "authentication_expired" | "model_unavailable" | "quota_exhausted" | "route_disallowed" | "permission_missing" | "source_scope_missing" | "text_consent_missing" | "image_consent_missing" | "preview_confirmation_missing" | "image_limits_unknown" | "probe_authorization_missing" | "capability_changed";
export type ModelBinding = { connection_id: string, origin: string, model_id: string, model_revision: string | null, route_revision: string, adapter_revision: string, };
export type CapabilityEvidence = { state: EvidenceState, reference: string | null, recorded_at: string | null, };
export type ImageCapabilityLimits = { mime_types: Array<string>, max_images: number, max_bytes: number, max_edge: number, max_pixels: number, max_wire_bytes: number, estimator_revision: string, preprocessing_revision: string, };
export type ModelCapabilityProfile = { id: string, revision: number, binding: ModelBinding, declared_text: CapabilityKnowledge, declared_images: CapabilityKnowledge, adapter_text: boolean, adapter_images: boolean, structured_output: CapabilityKnowledge, output_protocol_revision: string, context_tokens: number | null, output_tokens: number | null, image_limits: ImageCapabilityLimits | null, documentation_url: string | null, documentation_checked_at: string | null, text_probe: CapabilityEvidence, image_probe: CapabilityEvidence, text_quality: CapabilityEvidence, image_quality: CapabilityEvidence, };
export type AvailabilityFacts = { session_generation: number, connection: ConnectionState, authentication: AuthenticationMethod, quota: QuotaState, speech_installed: boolean, microphone_allowed: boolean, route_allowed: boolean, policy_revision: number, permission_revision: number, consent_revision: number, accessibility_allowed: boolean, screen_recording_allowed: boolean, source_scope_allowed: boolean, text_consent: boolean, image_consent: boolean, preview_confirmed: boolean, local_preview_requested: boolean, experimental_text_requested: boolean, synthetic_probe_authorized: boolean, };
export type FeatureAvailability = { feature: ModelFeature, profile_id: string | null, profile_revision: number | null, state: FeatureState, capture_allowed: boolean, dispatch_allowed: boolean, capture_reasons: Array<BlockReason>, dispatch_reasons: Array<BlockReason>, repair_actions: Array<string>, warnings: Array<string>, };
export type ModelCapabilityCatalog = { revision: number, profiles: Array<ModelCapabilityProfile>, };
export type ModelAvailabilitySnapshot = { speech_model: string | null, text_profile: ModelCapabilityProfile | null, vision_profile: ModelCapabilityProfile | null, connection: ConnectionState, quota: QuotaState, features: Array<FeatureAvailability>, };
export type ModelAvailabilityCommand = { "kind": "get", };
export type ProfileScope = { "kind": "personal", } | { "kind": "domain", name: string, };
export type ProfileValues = { level: Level, perspective: Perspective, 
/**
 * The saved custom role this profile selects when `perspective` is Custom.
 */
custom_role_id: string | null, intent: Intent, tone: Tone, format: Format, length: Length, locale: string, };
export type ProfileDraft = { name: string, scope: ProfileScope, values: ProfileValues, enabled: boolean, };
export type ProfileVersion = { id: string, revision: number, draft: ProfileDraft, deleted: boolean, };
export type ProfileSnapshot = { revision: number, versions: Array<ProfileVersion>, };
export type PreparationMode = "off" | "suggest" | "auto_prepare";
export type PreparationStatus = "off" | "suggestions" | "choice_required" | "plain_text_fallback" | "prepared_copy_only" | "unavailable";
export type PreparationCandidate = { id: string, revision: number, name: string, description: string, arguments: Array<ArgumentField>, source: string, };
export type PreparationPlan = { hash: string, capability_id: string, capability_revision: number, scope: CapabilityScope, arguments: { [key in string]?: string }, rendered_text: string, status: PreparationStatus, explanation: string, source: string, copy_only: boolean, phrase_version: string | null, };
export type PreparationView = { session: DictationKey, sequence: number, mode: PreparationMode, status: PreparationStatus, candidates: Array<PreparationCandidate>, plan: PreparationPlan | null, scope: CapabilityScope | null, notice: string, phrase_version: string | null, binding_saved: boolean, };
export type PreparationCommand = { "kind": "get", session: DictationKey, } | { "kind": "set_mode", session: DictationKey, mode: PreparationMode, } | { "kind": "refresh", session: DictationKey, } | { "kind": "choose", session: DictationKey, capability_id: string, arguments_json: string, } | { "kind": "copy", session: DictationKey, plan_hash: string, } | { "kind": "bind_phrase", session: DictationKey, plan_hash: string, } | { "kind": "unbind_phrase", session: DictationKey, } | { "kind": "clear", session: DictationKey, };
export type ProfileCommand = { "kind": "get", } | { "kind": "save", expected_revision: number, id: string | null, expected_version: number | null, draft: ProfileDraft, } | { "kind": "activate", expected_revision: number, id: string, expected_version: number, } | { "kind": "delete", expected_revision: number, id: string, expected_version: number, } | { "kind": "restore", expected_revision: number, id: string, expected_version: number, version: number, } | { "kind": "reset", expected_revision: number, };
export type ProfileReceipt = { id: string, revision: number, name: string, scope: ProfileScope, };
export type ResolvedProfile = { values: ProfileValues, style: EffectiveStyle, receipt: ProfileReceipt | null, intent_source: IntentSource, 
/**
 * The saved role text for a Custom perspective, resolved from preferences.
 */
custom_role: CustomRole | null, };
export type ProfileReply = { snapshot: ProfileSnapshot, resolved: ResolvedProfile, };
export type IntentSource = "session" | "selected_profile" | "personal_default";
export type RegistryError = "invalid" | "too_large" | "duplicate" | "foreign_scope" | "unsupported_metadata" | "unsafe_source" | "source_changed" | "cancelled" | "expired" | "conflict" | "storage" | "unavailable";
export type DestinationAdapter = "codex_project_skills" | "manual";
export type CapabilityScope = { destination_id: string, adapter: DestinationAdapter, app_version: string, project_id: string, account_scope: string, };
export type CapabilityKind = "skill" | "plugin" | "command" | "resource";
export type SourceMethod = "manual" | "manifest" | "project_skill_metadata" | "personal_skill_metadata";
export type CapabilityProvenance = { method: SourceMethod, source_key: string, metadata_sha256: string, source_version: string, };
export type GrammarKind = "unknown" | "reported_text_token" | "reported_structured_mention";
export type GrammarMetadata = { kind: GrammarKind, reported_token: string | null, documentation: string | null, };
export type ArgumentField = { name: string, required: boolean, description: string, };
export type CapabilityDescriptorV1 = { schema_version: number, id: string, revision: number, scope: CapabilityScope, kind: CapabilityKind, name: string, description: string, arguments: Array<ArgumentField>, grammar: GrammarMetadata, provenance: CapabilityProvenance, risk_note: string, permission_notes: Array<string>, enabled: boolean, };
export type CapabilityFact = "observed" | "registered" | "unknown" | "unsupported" | "stale" | "disabled";
export type FactEvidence = { state: CapabilityFact, checked_unix_ms: number | null, };
export type CapabilityAvailability = { discovered: FactEvidence, installed: FactEvidence, authenticated: FactEvidence, callable: FactEvidence, preparation: FactEvidence, reason: string, };
export type CapabilityRow = { descriptor: CapabilityDescriptorV1, availability: CapabilityAvailability, };
export type DestinationSetup = { adapter: DestinationAdapter, label: string, app_version: string, account_scope: string, };
export type DestinationView = { scope: CapabilityScope, label: string, project_label: string, revision: number, discovery_enabled: boolean, personal_discovery_enabled: boolean, };
export type ManualCapability = { kind: CapabilityKind, name: string, description: string, arguments: Array<ArgumentField>, grammar: GrammarMetadata, risk_note: string, permission_notes: Array<string>, };
export type CapabilityManifestV1 = { schema_version: number, scope: CapabilityScope, capabilities: Array<CapabilityDescriptorV1>, };
export type CatalogPreview = { token: string, scope: CapabilityScope, additions: Array<CapabilityDescriptorV1>, expires_in_seconds: number, };
export type RegistryView = { notice: string | null, epoch: number, suspended: boolean, destinations: Array<DestinationView>, active: CapabilityScope | null, rows: Array<CapabilityRow>, fresh_for_seconds: number, preview: CatalogPreview | null, };
export type RegistryCommand = { "kind": "open", } | { "kind": "get", } | { "kind": "close", } | { "kind": "cancel", } | { "kind": "add_destination", setup: DestinationSetup, } | { "kind": "activate", destination_id: string, } | { "kind": "refresh", destination_id: string, } | { "kind": "set_discovery", destination_id: string, expected_revision: number, enabled: boolean, } | { "kind": "set_personal_discovery", destination_id: string, expected_revision: number, enabled: boolean, } | { "kind": "remove_destination", destination_id: string, expected_revision: number, } | { "kind": "preview_manual", destination_id: string, capability: ManualCapability, } | { "kind": "preview_manifest", destination_id: string, } | { "kind": "apply", token: string, } | { "kind": "remove_capability", destination_id: string, capability_id: string, expected_revision: number, };
export type SelectionConnection = { profile_id: string, model_revision: number, origin: string, model: string, route: string, consent_revision: number, connection_nonce: string, settings_revision: number, };
export type WindowContextCommand = { "kind": "get", session: DictationKey, } | { "kind": "capture", session: DictationKey, } | { "kind": "refresh", session: DictationKey, } | { "kind": "omit", session: DictationKey, };
export type WindowContextPhase = "off" | "capturing" | "ready" | "expired" | "unavailable";
export type WindowContextView = { sequence: number, session: DictationKey, phase: WindowContextPhase, preview: WindowContextPreview | null, error: WindowError | null, error_message: string | null, };
export type WindowHostCommand = { "kind": "get", session: DictationKey, } | { "kind": "grant", session: DictationKey, connection: SelectionConnection, } | { "kind": "revoke", session: DictationKey, } | { "kind": "context", command: WindowContextCommand, };
export type WindowHostView = { context: WindowContextView, connection: SelectionConnection | null, consent_granted: boolean, source_qualified: boolean, unavailable_reason: string | null, };
export type SourceProofV1 = { schema_version: number, source_id: string, snapshot_id: string, text_sha256: string, adapter: string, };
export type WindowBounds = { x: number, y: number, width: number, height: number, };
export type WindowContextPreview = { context_id: string, source_app: string, document_label: string, source_proof: SourceProofV1, omissions: Array<string>, captured_unix_ms: number, age_ms: number, visible_utf16_start: number, visible_utf16_length: number, bounds: WindowBounds | null, truncated: boolean, text: string, };
export type WindowError = "disabled" | "consent_required" | "permission_required" | "source_denied" | "sensitive_source" | "source_changed" | "empty_window" | "unsupported_window" | "deadline" | "cancelled" | "expired" | "policy_changed" | "route_changed" | "invalid_input" | "unavailable";
export type SelectionHostCommand = { "kind": "get", session: DictationKey, } | { "kind": "grant", session: DictationKey, connection: SelectionConnection, } | { "kind": "revoke", session: DictationKey, } | { "kind": "context", command: SelectionContextCommand, };
export type SelectionHostView = { context: SelectionContextView, connection: SelectionConnection | null, consent_granted: boolean, source_qualified: boolean, unavailable_reason: string | null, };
export type SelectionContextCommand = { "kind": "get", session: DictationKey, } | { "kind": "capture", session: DictationKey, } | { "kind": "refresh", session: DictationKey, } | { "kind": "omit", session: DictationKey, };
export type SelectionContextView = { sequence: number, session: DictationKey, phase: SelectionContextPhase, preview: SelectionContextPreview | null, error: SelectionError | null, error_message: string | null, };
export type SelectionContextPhase = "off" | "capturing" | "ready" | "expired" | "unavailable";
export type SelectionContextPreview = { context_id: string, source_app: string, document_label: string, captured_unix_ms: number, age_ms: number, selected_utf16_start: number, selected_utf16_length: number, bounds: SelectionBounds | null, truncated: boolean, text: string, };
export type SelectionBounds = { x: number, y: number, width: number, height: number, };
export type SelectionError = "disabled" | "consent_required" | "permission_required" | "source_denied" | "sensitive_source" | "source_changed" | "empty_selection" | "unsupported_selection" | "deadline" | "cancelled" | "expired" | "policy_changed" | "route_changed" | "invalid_input" | "unavailable";
export type SchemaVersion = "1";
export type PracticePhase = "idle" | "practising" | "processing" | "ready" | "cancelled";
export type SessionKey = { session_id: string, generation: number, revision_id: number, };
export type OriginalSource = "synthetic_practice";
export type OriginalV1 = { text: string, source: OriginalSource, fixture_id: string, };
export type SessionSnapshotV1 = { schema_version: SchemaVersion, scope: OriginalSource, session: SessionKey | null, generation: number, event_sequence: number, monotonic_time_ms: number, phase: PracticePhase, original: OriginalV1 | null, };
export type PracticeCommandV1 = { "kind": "begin", practice_consent: boolean, } | { "kind": "stop", session: SessionKey, } | { "kind": "cancel", session: SessionKey, } | { "kind": "dismiss", } | { "kind": "get_session_snapshot", };
export type CommandEnvelopeV1 = { schema_version: SchemaVersion, command: PracticeCommandV1, };
export type ErrorCode = "malformed_command" | "oversized_command" | "consent_required" | "session_active" | "stale_session" | "invalid_transition" | "authority_unavailable";
export type ApiError = { code: ErrorCode, message: string, };
export type ApiResponseV1 = { "outcome": "accepted", snapshot: SessionSnapshotV1, } | { "outcome": "rejected", error: ApiError, };
export type EventKind = "began" | "stopped" | "original_ready" | "cancelled" | "dismissed" | "privacy_purged" | "expired";
export type LifecycleEventV1 = { schema_version: SchemaVersion, session_id: string | null, revision_id: number | null, generation: number, event_sequence: number, monotonic_time_ms: number, kind: EventKind, snapshot: SessionSnapshotV1, };
export type DictationPhase = "idle" | "requesting_permission" | "loading_model" | "arming" | "recording" | "transcribing" | "ready" | "cancelled" | "failed";
export type DictationSource = "captured_speech" | "selected_code_phrase" | "restored_history" | "selection";
export type DictationKey = { session_id: string, generation: number, revision_id: number, };
export type DictationFault = { code: string, message: string, };
export type DictationSnapshot = { schema_version: number, session: DictationKey | null, generation: number, event_sequence: number, monotonic_time_ms: number, phase: DictationPhase, model_id: string | null, source: DictationSource | null, original: string | null, draft: string | null, error: DictationFault | null, retry_available: boolean, mapping_summary: MappingSummary | null, 
/**
 * Native entry receipt for this session; absent for ordinary selected-mode starts.
 */
mode_entry: ModeEntry | null, };
export type MappingSummary = { applied_count: number, version_ids: Array<string>, requires_review: boolean, notice: string | null, };
export type DictationCommand = { "kind": "snapshot", } | { "kind": "start", device_id: string | null, literal: boolean, } | { "kind": "stop", session: DictationKey, } | { "kind": "retry", session: DictationKey, } | { "kind": "cancel", session: DictationKey, } | { "kind": "dismiss", } | { "kind": "edit_draft", session: DictationKey, text: string, } | { "kind": "copy_draft", session: DictationKey, } | { "kind": "copy_original", session: DictationKey, };
export type DictationEnvelope = { schema_version: number, command: DictationCommand, };
export type DictationReply = { "outcome": "accepted", snapshot: DictationSnapshot, } | { "outcome": "rejected", error: DictationFault, };
export type CaptureMeter = { session: DictationKey, level: number, peak: number, clipping: boolean, elapsed_ms: number, sample_timestamp_ms: number, sequence: number, };
export type Preferences = { mode: Mode, mappings_enabled: boolean, mapping_domain: string | null, dictation_shortcut: string, shortcut_behavior: ShortcutBehavior, cancel_shortcut: string, contextual_shortcut: string | null, plain_shortcut: string | null, prompt_shortcut: string | null, contextual_source: ContextualSource, contextual_capture_enabled: boolean, 
/**
 * The one rewriter the user approved to receive captured screen text, as a
 * native route key. A different rewriter never inherits this approval.
 */
context_share_route: string | null, 
/**
 * Command shortcut: stop at the review panel instead of pasting the result
 * at the cursor. Off by default.
 */
command_review_before_insert: boolean, input_device_id: string | null, open_at_login: boolean, enhancement_level: EnhancementLevel, perspective: Perspective, style_rules: Array<StyleRule>, output_intent: Intent, tone: Tone, text_format: Format, text_length: Length, locale: string, context_enabled: boolean, history_enabled: boolean, history_days: number, auto_send: AutoSend, external_trigger: boolean, 
/**
 * Which generation of default shortcuts this profile has adopted. Absent
 * in older saved data, which therefore reads as 0 and is migrated once.
 */
shortcut_defaults_version: number, 
/**
 * User-authored Prompt-mode roles, selected with `perspective: custom`.
 */
custom_roles: Array<CustomRole>, custom_role_id: string | null, 
/**
 * The downloaded term-matching ("meaning") model the user turned on, by
 * catalog id. `None`, the default, leaves cue selection to exact triggers.
 */
meaning_model_id: string | null, };
export type AutoSend = { openai: boolean, anthropic: boolean, openrouter: boolean, chatgpt: boolean, claude_code: boolean, codex: boolean, grok: boolean, antigravity: boolean, gemini: boolean, cursor: boolean, opencode: boolean, copilot: boolean, qwen: boolean, kimi: boolean, };
export type Mode = "dictate" | "jargon";
export type EnhancementLevel = "low" | "medium" | "high";
export type Perspective = "auto" | "software_engineer" | "founder" | "web_designer" | "marketer" | "physician" | "lawyer" | "researcher" | "product_manager" | "writer" | "game_developer" | "agentic_engineer" | "social_media_creator" | "data_analyst" | "devops_engineer" | "ai_visual_creator" | "security_engineer" | "custom";
export type CustomRole = { id: string, name: string, prompt: string, };
export type ShortcutBehavior = "hold" | "toggle";
export type ContextualSource = "readable_text" | "screenshot";
export type InvocationCommand = { "kind": "get", session: DictationKey, } | { "kind": "run", session: DictationKey, plan_id: string, } | { "kind": "cancel", session: DictationKey, operation_id: string, } | { "kind": "approval", session: DictationKey, operation_id: string, request_id: string, approve: boolean, };
export type InvocationPhase = "prepared" | "checking" | "submitted" | "awaiting_approval" | "completed" | "failed" | "cancelled_before_dispatch" | "cancelled" | "outcome_unknown";
export type InvocationError = "invalid_plan" | "stale_authority" | "already_consumed" | "unavailable" | "account_changed" | "capability_changed" | "policy_changed" | "transport" | "protocol" | "deadline" | "approval_denied" | "cancelled";
export type InvocationApproval = { request_id: string, thread_id: string, turn_id: string, command: string, cwd: string, reason: string, can_approve: boolean, };
export type InvocationReceipt = { operation_id: string, plan_id: string, phase: InvocationPhase, thread_id: string | null, turn_id: string | null, approval: InvocationApproval | null, error: InvocationError | null, output: string | null, notice: string, };
export type InvocationReview = { plan_id: string, session: DictationKey, skill_name: string, project: string, account: string, request: string, scope: string, expires_in_ms: number, };
export type InvocationView = { review: InvocationReview | null, receipt: InvocationReceipt | null, };
export type InvocationSkillReview = { id: string, name: string, body: string, model: string, source: string, expires_in_ms: number, };
export type InvocationHostCommand = { "kind": "get", session: DictationKey, } | { "kind": "create_profile", session: DictationKey, } | { "kind": "choose_executable", session: DictationKey, } | { "kind": "review_skill", session: DictationKey, plan_hash: string, model: string, } | { "kind": "confirm_skill", session: DictationKey, review_id: string, allow_personal_account_use: boolean, allow_read_only_scope: boolean, } | { "kind": "run", session: DictationKey, plan_id: string, } | { "kind": "cancel", session: DictationKey, operation_id: string, } | { "kind": "deny_approval", session: DictationKey, operation_id: string, request_id: string, } | { "kind": "disconnect", session: DictationKey, };
export type InvocationHostView = { session: DictationKey, invocation: InvocationView, profile_path: string | null, executable_selected: boolean, skill_review: InvocationSkillReview | null, notice: string, };
export type StyleRule = { id: string, body: string, enabled: boolean, };
export type RecognitionHint = { spelling: string, enabled: boolean, };
export type RecognitionConfig = { enabled: boolean, hints: Array<RecognitionHint>, };
export type RecognitionSnapshot = { revision: number, config: RecognitionConfig, };
export type RecognitionReceipt = { model_id: string, engine_supports_hints: boolean, hints_enabled: boolean, active_hint_count: number, config_revision: number, literal: boolean, };
export type CleanupPreview = { session: DictationKey, before: string, after: string, removed_spaces: number, changed: boolean, };
export type RecognitionCommand = { "kind": "get", } | { "kind": "save", expected_revision: number, config: RecognitionConfig, } | { "kind": "preview_cleanup", session: DictationKey, } | { "kind": "apply_cleanup", session: DictationKey, } | { "kind": "dismiss_cleanup", session: DictationKey, };
export type RecognitionReply = { "kind": "settings", snapshot: RecognitionSnapshot, session_receipt: RecognitionReceipt | null, session: DictationKey | null, cleanup_eligible: boolean, draft_kind: HistoryRevisionKind | null, } | { "kind": "preview", preview: CleanupPreview, } | { "kind": "applied", session: DictationKey, } | { "kind": "dismissed", };
export type HistoryCommand = { "kind": "list", offset: number, limit: number, } | { "kind": "read", id: string, expected_generation: number, } | { "kind": "save_selected", session: HistoryRevisionIdentity, selection: HistorySelection, expected_generation: number, } | { "kind": "delete", id: string, expected_generation: number, } | { "kind": "delete_all", expected_generation: number, } | { "kind": "export_selected", ids: Array<string>, expected_generation: number, } | { "kind": "restore_to_review", id: string, expected_generation: number, } | { "kind": "dismiss", } | { "kind": "reopen", };
export type HistoryReply = { "kind": "page", page: HistoryPage, } | { "kind": "record", record: HistoryRecord, generation: number, } | { "kind": "saved", id: string, status: HistoryStatus, } | { "kind": "changed", status: HistoryStatus, } | { "kind": "exported", count: number, } | { "kind": "restored", } | { "kind": "cancelled", } | { "kind": "dismissed", } | { "kind": "committed", effect: HistoryEffect, };
export type HistorySelection = "original" | "draft";
export type HistoryEffect = "save" | "delete" | "export" | "restore";
export type HistoryPage = { status: HistoryStatus, entries: Array<HistoryListEntry>, next_offset: number | null, };
export type HistoryRecord = { summary: HistorySummary, text: string, };
export type HistoryRevisionIdentity = { session_id: string, generation: number, revision_id: number, };
export type HistoryStatus = { enabled: boolean, retention: HistoryRetention, effective_max_age_ms: number, generation: number, count: number, clock_rollback: boolean, };
export type HistorySummary = { id: string, identity: HistoryRevisionIdentity, source: HistorySource, revision_kind: HistoryRevisionKind, source_revision: HistoryRevisionIdentity | null, restored_from_history_id: string | null, completed_at_ms: number, expires_at_ms: number, 
/**
 * The model request that produced this text carried a window screenshot. Records saved
 * before this was recorded read as false.
 */
screenshot: boolean, };
export type HistoryListEntry = { summary: HistorySummary, snippet: string, };
export type HistorySource = "captured_speech" | "selected_code_phrase" | "restored_history" | "selection";
export type HistoryRevisionKind = "original" | "mapped" | "proposed" | "user_edit" | "cleaned" | "context_changed" | "exact_expansion" | "restored";
export type HistoryRetention = "one_day" | "seven_days" | "thirty_days";
export type ComposeOptions = { use_profile_style: boolean, intent: Intent, tone: Tone, format: Format, length: Length, locale: string, };
export type CompositionCommand = { "kind": "connection", } | { "kind": "connect", origin: string, model: string, output_tokens: number, consent: boolean, protocol: LocalProtocol, } | { "kind": "discover_local", origin: string | null, } | { "kind": "start_local_runtime", runtime: LocalRuntimeId, } | { "kind": "test_local", } | { "kind": "disconnect", } | { "kind": "get", session: DictationKey, } | { "kind": "compose", session: DictationKey, options: ComposeOptions, rewrite_expanded_prompt: boolean, } | { "kind": "send", session: DictationKey, preview_id: string, 
/**
 * Opt in to sending this provider's hotkey rewrites without asking.
 */
always_send: boolean, } | { "kind": "retry", session: DictationKey, } | { "kind": "cancel", session: DictationKey, } | { "kind": "use_result", session: DictationKey, attempt_id: string, acknowledged: boolean, } | { "kind": "copy_result", session: DictationKey, attempt_id: string, acknowledged: boolean, } | { "kind": "keep_original", session: DictationKey, } | { "kind": "choose", session: DictationKey, choice_id: string, };
export type LocalProtocol = "llama_cpp" | "openai";
export type LocalRuntimeId = "ollama" | "lm_studio";
export type CompositionPhase = "composing" | "awaiting_send" | "review" | "failed" | "cancelled";
export type CompositionInput = { copy_only: boolean, profile: ProfileReceipt | null, baseline: string, level: Level, perspective: string, route: string, model: string, 
/**
 * The request carries a screenshot of the window, so the result says so.
 */
screenshot: boolean, };
export type CompositionView = { remote_preview: RemotePreview | null, remote_error: RemoteFailure | null, session: DictationKey, sequence: number, phase: CompositionPhase, review: ReviewData | null, error: string | null, input: CompositionInput | null, 
/**
 * Hotkey rewrite: the result is delivered to the dictated app, not kept for review.
 */
auto_deliver: boolean, };
export type RemotePreview = { previewId: string, origin: string, model: string, consentRevision: number, includedClasses: Array<string>, wireBytes: number, conservativeInputTokens: number, reservedOutputTokens: number, exactJson: string, metadataOnly: boolean, imageMetadata: ImageEvidenceV2 | null, imageTokenCount: number | null, };
export type RemoteFailure = { code: string, requestMayHaveBeenReceived: boolean, usageMayHaveBeenCharged: boolean, };
export type ReviewData = { settings_revision: number, result: ModelResultV1, final_text: string | null, receipt: ReviewReceipt, choices: Array<[string, string]>, addition_spans: Array<AdditionSpan>, };
export type Identity = { schema_version: number, session_id: string, revision_id: number, generation: number, attempt_id: string, };
export type PolicyStamp = { built_in_policy_version: string, perspective_policy_version: string, workspace_policy_digest: string, consent_revision: number, };
export type ReviewReceipt = { outcome: string, selected_mapping_refs: Array<MappingRef>, selected_context_ids: Array<string>, identity: Identity, policy: PolicyStamp, level: Level, selected_perspective: Perspective, selected_role_name: string | null, resolved_perspective: ResolvedPerspective | null, intent: Intent, style: EffectiveStyle, connection_profile_id: string, model_profile_revision: number, material_flags: Array<string>, requires_review: boolean, };
export type AdditionSpan = { addition_id: string, start_utf8: number, end_utf8: number, };
export type Level = "low" | "medium" | "high";
export type ResolvedPerspective = "neutral" | "software_engineer" | "founder" | "web_designer" | "marketer" | "physician" | "lawyer" | "researcher" | "product_manager" | "writer" | "game_developer" | "agentic_engineer" | "social_media_creator" | "data_analyst" | "devops_engineer" | "ai_visual_creator" | "security_engineer" | "custom";
export type RuleSource = "neutral" | "personal_default" | "workspace_suggestion" | "selected_profile" | "session" | "spoken_task";
export type RuleRef = { source: RuleSource, id: string, revision: number, };
export type EffectiveStyle = { tone: Tone, format: Format, length: Length, locale: string, tone_source: RuleRef, format_source: RuleRef, length_source: RuleRef, locale_source: RuleRef, };
export type MappingRef = { mapping_id: string, version: number, };
export type ModelResultV1 = { "status": "proposed", text: string, change_categories: Array<ChangeCategory>, applied_mapping_refs: Array<MappingRef>, used_context_ids: Array<string>, resolved_perspective: ResolvedPerspective, additions: Array<Addition>, assumptions: Array<string>, warnings: Array<string>, capability_suggestions: Array<CapabilitySuggestion>, } | { "status": "unchanged", reason_code: UnchangedReason, resolved_perspective: ResolvedPerspective, } | { "status": "needs_choice", question: string, choices: Array<Choice>, } | { "status": "unavailable", reason_code: UnavailableReason, };
export type ChangeCategory = "spelling" | "punctuation" | "grammar" | "terminology" | "structure" | "style" | "suggested_approach";
export type Addition = { id: string, category: AdditionCategory, text: string, occurrence: number, rationale: string, };
export type AdditionCategory = "method" | "sequence" | "tradeoff" | "success_criterion";
export type CapabilitySuggestion = { capability_id: string, reason: string, arguments_json: string, };
export type Choice = { interpretation: string, evidence_refs: Array<string>, };
export type UnchangedReason = "already_clear" | "insufficient_support" | "literal_preserved";
export type UnavailableReason = "unsupported_request" | "insufficient_context";
export type Intent = "prompt" | "fluent_writing";
export type Tone = "preserve" | "neutral" | "warm" | "direct" | "formal";
export type Format = "preserve" | "paragraphs" | "bullets" | "numbered";
export type Length = "preserve" | "concise" | "expanded";
export type OutputCommand = { "kind": "get", session: DictationKey, } | { "kind": "request_permission", } | { "kind": "choose_destination", session: DictationKey, } | { "kind": "preview_selection", session: DictationKey, } | { "kind": "prepare", session: DictationKey, replace_selection: boolean, } | { "kind": "commit", session: DictationKey, token: string, } | { "kind": "restore_original", session: DictationKey, operation_id: string, } | { "kind": "confirm_inserted", session: DictationKey, operation_id: string, } | { "kind": "restore_clipboard", session: DictationKey, operation_id: string, destination_checked: boolean, };
export type OutputView = { output_revision: number, session: DictationKey, destination: DestinationSummary | null, selection_preview: SelectionPreview | null, receipt: InsertionReceipt | null, reason_message: string, permission_granted: boolean, can_insert: boolean, };
export type DestinationSummary = { adapter: AdapterId, display_name: string, qualified: boolean, selection_replacement_required: boolean, reason: Reason, };
export type SelectionPreview = { text: string, truncated: boolean, selected_utf16_length: number, };
export type InsertionReceipt = { operation_id: string, outcome: Outcome, reason: Reason, adapter: AdapterId, strategy: Strategy, verification: Verification, clipboard_restored: boolean | null, clipboard_recovery_available: boolean, original_recovery_available: boolean, };
export type Outcome = "verified_inserted" | "attempted_unverified" | "not_inserted";
export type Verification = "readback" | "user_confirmation" | "none";
export type AdapterId = "text_edit_plain_text" | "synthetic_native_field" | "unsupported";
export type Strategy = "direct_accessibility" | "clipboard_paste";
export type Reason = "none" | "permission_required" | "target_unavailable" | "unsupported_target" | "executable_target" | "secure_field" | "read_only" | "proof_incomplete" | "target_changed" | "process_exited" | "selection_requires_consent" | "adapter_unqualified" | "clipboard_unsupported" | "clipboard_changed" | "busy" | "cancelled_before_dispatch" | "authorization_rejected" | "already_dispatched" | "text_unsupported" | "dispatch_unconfirmed" | "readback_mismatch" | "recovery_unavailable" | "recovery_changed" | "expired" | "native_unavailable" | "activation_failed";
export type MeaningError = { "code": "unknown_model" } | { "code": "not_downloaded" } | { "code": "busy" } | { "code": "cancelled" } | { "code": "timeout" } | { "code": "download" } | { "code": "integrity" } | { "code": "disk_space" } | { "code": "disk_full" } | { "code": "unsafe_path" } | { "code": "io" } | { "code": "state" } | { "code": "model", "detail": string };
export type MeaningModelState = { "state": "not_downloaded" } | { "state": "downloading", completed_bytes: number, total_bytes: number, } | { "state": "downloaded" } | { "state": "loading" } | { "state": "ready" } | { "state": "failed", error: MeaningError, };
export type MeaningModelStatus = { id: string, name: string, summary: string, license: string, download_bytes: number, memory_bytes: number, 
/**
 * The files are on disk and match their manifest.
 */
downloaded: boolean, state: MeaningModelState, };
export type MeaningSnapshot = { 
/**
 * The model term matching uses, or `None` when it is off.
 */
selected_model_id: string | null, models: Array<MeaningModelStatus>, };
export type MeaningCommand = { "kind": "status", } | { "kind": "download", id: string, } | { "kind": "select", id: string | null, } | { "kind": "remove", id: string, } | { "kind": "cancel", };
