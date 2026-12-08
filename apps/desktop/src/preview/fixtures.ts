// Fake but realistic state for the browser preview. Nothing here is real user data.
import type {
  DictationSnapshot,
  HistorySummary,
  Preferences,
  ModeEntry,
} from "../generated/contracts";
import type { SpeechModel, SpeechState } from "../dictation-ipc";
import type { LibraryState, MappingVersion } from "../mappingTypes";
import type { Scenario } from "./scenario";

export const SESSION = {
  session_id: "preview-session",
  generation: 1,
  revision_id: 1,
};
export const ORIGINAL =
  "um so can you make the signup page uh load faster like the hero image is huge and also the form jumps around";
export const DRAFT =
  "Make the signup page load faster. The hero image is too large, and the form shifts as the page loads. Optimize the image and reserve space for the form so the layout stays stable.";

export function preferences(): Preferences {
  return {
    mode: "jargon",
    mappings_enabled: true,
    mapping_domain: null,
    dictation_shortcut: "Control+Shift+Space",
    shortcut_behavior: "hold",
    cancel_shortcut: "Escape",
    contextual_shortcut: "Control+Shift+C",
    plain_shortcut: null,
    prompt_shortcut: "Control+Shift+P",
    contextual_source: "readable_text",
    contextual_capture_enabled: false,
    context_share_route: null,
    command_review_before_insert: false,
    input_device_id: null,
    open_at_login: false,
    enhancement_level: "medium",
    perspective: "software_engineer",
    custom_roles: [],
    custom_role_id: null,
    meaning_model_id: null,
    style_rules: [
      { id: "r1", body: "Prefer short sentences.", enabled: true },
      { id: "r2", body: "Never use exclamation marks.", enabled: false },
    ],
    output_intent: "prompt",
    tone: "direct",
    text_format: "preserve",
    text_length: "concise",
    locale: "en-US",
    context_enabled: false,
    history_enabled: true,
    history_days: 7,
    auto_send: {
      openai: false,
      anthropic: false,
      openrouter: false,
      chatgpt: false,
      claude_code: false,
      codex: false,
      grok: false,
      antigravity: false,
      gemini: false,
      cursor: false,
      opencode: false,
      copilot: false,
      qwen: false,
      kimi: false,
    },
    external_trigger: false,
    shortcut_defaults_version: 2,
  };
}

const MB = 1_000_000;
// Mirrors the real catalog in crates/jargon-speech/src/catalog.rs (sizes, meters,
// recommendation). Preview ids are short; the native ids are longer.
const WHISPER_LANGUAGES = Array.from({ length: 99 }, (_, i) => `l${i}`);
const PARAKEET_LANGUAGES = [
  "bg",
  "hr",
  "cs",
  "da",
  "nl",
  "en",
  "et",
  "fi",
  "fr",
  "de",
  "el",
  "hu",
  "it",
  "lv",
  "lt",
  "mt",
  "pl",
  "pt",
  "ro",
  "sk",
  "sl",
  "es",
  "sv",
  "ru",
  "uk",
];
const model = (
  id: string,
  name: string,
  bytes: number,
  speedScore: number,
  accuracyScore: number,
  summary: string,
  parakeet = false,
): SpeechModel => ({
  id,
  name,
  downloadBytes: bytes,
  installedBytes: bytes,
  license: parakeet ? "CC-BY-4.0" : "MIT",
  languages: parakeet ? PARAKEET_LANGUAGES : WHISPER_LANGUAGES,
  supportsTranslation: false,
  supportsInitialPrompt: !parakeet,
  supportsLanguageSelection: false,
  speedScore,
  accuracyScore,
  recommended: parakeet,
  summary,
});
export const SPEECH_CATALOG: SpeechModel[] = [
  model(
    "parakeet-tdt-0.6b-v3",
    "Parakeet V3 INT8",
    478_517_071,
    85,
    80,
    "Fast and accurate",
    true,
  ),
  model(
    "whisper-small",
    "Whisper Small",
    487_601_967,
    85,
    60,
    "Light and quick",
  ),
  model("whisper-medium", "Whisper Medium", 491_852_915, 60, 75, "Balanced"),
  model(
    "whisper-large-v3-turbo",
    "Whisper Large Turbo",
    1_624_555_275,
    40,
    80,
    "High accuracy",
  ),
  model(
    "whisper-large",
    "Whisper Large",
    1_081_140_203,
    30,
    85,
    "Most accurate",
  ),
];

export function speechState(scenario: Scenario): SpeechState {
  const row = (
    id: string,
    installed: boolean,
    error: string | null = null,
  ) => ({
    id,
    installed,
    verified: installed,
    error,
  });
  const mixed = scenario.models === "mixed";
  const ready = scenario.models === "ready";
  const installed = (id: string) =>
    ready
      ? id === "parakeet-tdt-0.6b-v3"
      : mixed &&
        [
          "parakeet-tdt-0.6b-v3",
          "whisper-small",
          "whisper-large-v3-turbo",
        ].includes(id);
  return {
    busy: mixed,
    status: {
      selectedModelId: mixed || ready ? "parakeet-tdt-0.6b-v3" : null,
      selectionError: null,
      loadedModelId: mixed || ready ? "parakeet-tdt-0.6b-v3" : null,
      models: SPEECH_CATALOG.map((m) =>
        row(
          m.id,
          installed(m.id),
          mixed && m.id === "whisper-large-v3-turbo"
            ? "Verification failed: file hash mismatch. Remove and download again."
            : null,
        ),
      ),
      operation: mixed
        ? { modelId: "whisper-medium", phase: "downloading" }
        : null,
    },
    catalog: SPEECH_CATALOG,
  };
}

// Mirrors crates/jargon-bundled-rewrite/src/catalog.rs.
export const REWRITE_CATALOG = [
  {
    id: "qwen3-4b-instruct",
    name: "Qwen3 4B",
    revision: 1,
    downloadBytes: 2497 * MB,
    license: "Apache-2.0",
    quantization: "Q4_K_M",
    contextTokens: 8192,
    qualityStatus: "experimental",
    summary: "Balanced. A good first choice",
    speedScore: 62,
    qualityScore: 68,
    recommended: true,
  },
  {
    id: "qwen25-1_5b",
    name: "Qwen2.5 1.5B",
    revision: 1,
    downloadBytes: 1117 * MB,
    license: "Apache-2.0",
    quantization: "Q4_K_M",
    contextTokens: 8192,
    qualityStatus: "experimental",
    summary: "Smallest and fastest. Can miss on longer rewrites",
    speedScore: 90,
    qualityScore: 38,
    recommended: false,
  },
  {
    id: "granite-4_0-micro",
    name: "Granite 4.0 Micro",
    revision: 1,
    downloadBytes: 2100 * MB,
    license: "Apache-2.0",
    quantization: "Q4_K_M",
    contextTokens: 8192,
    qualityStatus: "experimental",
    summary: "Light and quick, from IBM",
    speedScore: 72,
    qualityScore: 58,
    recommended: false,
  },
  {
    id: "phi-4-mini",
    name: "Phi-4 Mini",
    revision: 1,
    downloadBytes: 2492 * MB,
    license: "MIT",
    quantization: "Q4_K_M",
    contextTokens: 8192,
    qualityStatus: "experimental",
    summary: "Compact, from Microsoft",
    speedScore: 64,
    qualityScore: 64,
    recommended: false,
  },
  {
    id: "mistral-7b",
    name: "Mistral 7B",
    revision: 1,
    downloadBytes: 4373 * MB,
    license: "Apache-2.0",
    quantization: "Q4_K_M",
    contextTokens: 8192,
    qualityStatus: "experimental",
    summary: "Larger and steadier. Wants 16 GB of memory",
    speedScore: 38,
    qualityScore: 76,
    recommended: false,
  },
  {
    id: "qwen25-7b",
    name: "Qwen2.5 7B",
    revision: 1,
    downloadBytes: 4683 * MB,
    license: "Apache-2.0",
    quantization: "Q4_K_M",
    contextTokens: 8192,
    qualityStatus: "experimental",
    summary: "Most capable here. Wants 16 GB of memory",
    speedScore: 34,
    qualityScore: 84,
    recommended: false,
  },
];

const day = 86_400_000;
export function historyEntries(scenario: Scenario): HistorySummary[] {
  if (scenario.history === "empty") return [];
  const now = Date.now();
  return [0, 1, 2, 3, 4].map((i) => ({
    id: `h${i}`,
    identity: { session_id: `s${i}`, generation: 1, revision_id: 1 },
    source: "captured_speech" as const,
    revision_kind: (
      ["proposed", "original", "user_edit", "proposed", "cleaned"] as const
    )[i],
    source_revision: null,
    restored_from_history_id: null,
    completed_at_ms: now - i * 3 * 3_600_000 - i * 17 * 60_000,
    expires_at_ms: now + (7 - i) * day,
    screenshot: i === 0,
  }));
}
export const HISTORY_TEXT = [
  DRAFT,
  "Add a dark mode toggle to the settings page and remember the choice between launches.",
  "Reply to Sam: Thursday works, let's do 2pm. I'll send the agenda tonight.",
  "Write a migration that adds a nullable archived_at column to projects, then backfill it from deleted_at.",
  "Summarize this thread for the standup: three blockers, two decisions, one ask.",
];

function version(
  label: string,
  alias: string,
  body: string,
  kind: MappingVersion["draft"]["kind"],
  i: number,
): MappingVersion {
  return {
    mappingId: `m${i}`,
    versionId: `v${i}`,
    revision: 1,
    digest: `sha256-${i}`,
    schemaVersion: 1,
    draft: {
      label,
      aliases: [
        { text: alias, caseSensitive: false, allowProtectedWholeSpan: false },
      ],
      kind,
      activation: kind === "phrase" ? "inline" : "evidence_only",
      body,
      domain: null,
      locale: "en-US",
      scope: "personal",
      source: "manual",
      author: "You",
      applicability: "Anywhere I dictate",
      positiveExamples: [],
      negativeExamples: [],
      approval: "local",
      enabled: true,
    },
  };
}
export function library(): LibraryState {
  return {
    schemaVersion: 1,
    epoch: 4,
    entries: [
      version(
        "Kube context",
        "kube context",
        "kubectl config use-context staging",
        "phrase",
        1,
      ),
      version(
        "PR template",
        "pr template",
        "## Summary\n\n## Test plan\n",
        "phrase",
        2,
      ),
      version(
        "Sev one",
        "sev one",
        "A customer-facing outage affecting more than 5% of traffic.",
        "meaning",
        3,
      ),
    ],
  };
}

export function snapshotFor(
  phase: string,
  seq: number,
  modeEntry: ModeEntry | null = null,
): DictationSnapshot {
  const active = phase !== "idle";
  const done = phase === "ready";
  return {
    schema_version: 2,
    mode_entry: active && phase !== "cancelled" ? modeEntry : null,
    session: active ? SESSION : null,
    generation: 1,
    event_sequence: seq,
    monotonic_time_ms: seq * 100,
    phase: phase as DictationSnapshot["phase"],
    model_id: active ? "parakeet-tdt-0.6b-v3" : null,
    source: active ? "captured_speech" : null,
    original: done ? ORIGINAL : null,
    draft: done ? DRAFT : null,
    error:
      phase === "failed"
        ? {
            code: "no_speech",
            message:
              "No speech was detected. Check that the right microphone is selected and try again.",
          }
        : null,
    retry_available: phase === "failed",
    mapping_summary: done
      ? {
          applied_count: 0,
          version_ids: [],
          requires_review: false,
          notice: null,
        }
      : null,
  };
}
