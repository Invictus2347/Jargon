/** Props-only view of validated jargon-compose v1 results. Native authority owns all IDs and actions. */
export interface LocalConnectionInput {
  origin: string;
  model: string;
  outputTokens: number;
  consent: true;
  /** Defaults to llama.cpp's own API. */
  protocol?: "llama_cpp" | "openai";
}
interface LocalConnectionProfile {
  profileId: string;
  revision: number;
  origin: string;
  model: string;
  outputTokens: number;
  routeConsentReference: string;
  protocol?: "llama_cpp" | "openai";
}
interface LocalProbeReceipt {
  schemaVersion: number;
  protocol: string;
  serverBuild: string;
  model: string;
  contextTokens: number;
  reportedContextTokens: number;
  vocabularySize: number;
  templateDigest: string;
  fingerprint: string;
  protocolQualified: boolean;
  semanticStatus: string;
  modelIdentitySource: string;
}
export interface LocalEndpointSnapshot {
  schemaVersion: number;
  generation: number;
  probing: boolean;
  profile: LocalConnectionProfile | null;
  probe: LocalProbeReceipt | null;
}
interface CompositionAddition {
  id: string;
  category: "method" | "sequence" | "tradeoff" | "success_criterion";
  text: string;
  occurrence: number;
  rationale: string;
}
type CompositionResult =
  | {
      status: "proposed";
      text: string;
      change_categories: string[];
      applied_mapping_refs: { mapping_id: string; version: number }[];
      used_context_ids: string[];
      resolved_perspective: string;
      additions: CompositionAddition[];
      assumptions: string[];
      warnings: string[];
      capability_suggestions: {
        capability_id: string;
        reason: string;
        arguments_json: string;
      }[];
    }
  | { status: "unchanged"; reason_code: string; resolved_perspective: string }
  | {
      status: "needs_choice";
      question: string;
      choices: { interpretation: string; evidence_refs: string[] }[];
    }
  | { status: "unavailable"; reason_code: string };
export interface CompositionReviewData {
  result: CompositionResult;
  final_text: string | null;
  receipt: {
    identity: {
      schema_version: number;
      session_id: string;
      revision_id: number;
      generation: number;
      attempt_id: string;
    };
    level: string;
    selected_perspective: string;
    selected_role_name?: string | null;
    resolved_perspective: string | null;
    intent: string;
    material_flags: string[];
    requires_review: boolean;
    connection_profile_id: string;
    model_profile_revision: number;
  };
  choices: [string, string][];
  addition_spans: {
    addition_id: string;
    start_utf8: number;
    end_utf8: number;
  }[];
}
