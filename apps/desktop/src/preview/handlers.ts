// Fake native command layer. One handler per Tauri command the UI calls.
// Unknown commands reject loudly and are recorded on window.__previewMissing.
import type {
  DictationSnapshot,
  MeaningSnapshot,
  Preferences,
} from "../generated/contracts";
import type { SpeechState } from "../dictation-ipc";
import type { ShellStatus } from "../shellIpc";
import { bus } from "./bus";
import {
  DRAFT,
  HISTORY_TEXT,
  ORIGINAL,
  REWRITE_CATALOG,
  SESSION,
  SPEECH_CATALOG,
  historyEntries,
  library,
  preferences,
  snapshotFor,
  speechState,
} from "./fixtures";
import { scenario } from "./scenario";
import { practiceReps } from "../firstRunLogic";

type Args = Record<string, unknown>;
type Handler = (args: Args) => unknown;
/** A string argument as the app sends it; anything else reads as `fallback`. */
const text = (value: unknown, fallback: string) =>
  typeof value === "string" ? value : fallback;
const cmd = (args: Args) =>
  JSON.parse(text(args.payload, "{}")) as { kind: string } & Args;

// The native "sample" command returns this authoring draft (Friday outlook).
const samplePhrase = () => ({
  label: "Friday outlook",
  aliases: [
    {
      text: "Thank God it’s Friday",
      caseSensitive: false,
      allowProtectedWholeSpan: false,
    },
  ],
  kind: "instruction",
  activation: "explicit_whole_utterance",
  body: "Check my email, bank statements and earnings from the past week. What needs action this week? What is my net income and what can I spend? Give me a weekend outlook, plan and budget.",
  domain: null,
  locale: "en",
  scope: "personal",
  source: "personal",
  author: "local user",
  applicability: "",
  positiveExamples: [],
  negativeExamples: [],
  approval: "local",
  enabled: false,
});

// ---- shared mutable state ------------------------------------------------
let seq = 10;
// First-run practice: the fake transcript is the line the current rep suggests.
const OWN_LINE =
  "um so I think we should like move the standup to ten, uh, starting Monday";
const PRACTICE_REWRITES: Record<string, string> = {
  message: "Running 10 minutes late (traffic). Start without me.",
  prompt:
    "Fix Google sign-in on the login page.\n1. Reproduce the failure.\n2. Find the root cause.\n3. Add a regression test.",
  own: "Let's move standup to 10:00, starting Monday.",
  email:
    "Hi Sam,\nThe March invoice is still unpaid. Could you settle it by Friday?\nThanks.",
};
const practiceField = () =>
  document.querySelector<HTMLTextAreaElement>("[data-practice-kind]");
const practiceLine = () => {
  const field = practiceField();
  if (!field) return null;
  return field.dataset.practiceLine || OWN_LINE;
};
// Which preview key is held: Alt+Space stands in for Dictation (no receipt),
// Alt+P for the Prompt key (the native receipt says "prompt").
let heldEntry: "plain" | "prompt" | null = scenario.modeEntry;
const practiceSnapshot = (phase: string, sequence: number) => {
  const base = snapshotFor(phase, sequence, heldEntry);
  const line = phase === "ready" ? practiceLine() : null;
  return line ? { ...base, original: line, draft: line } : base;
};
let dictation: DictationSnapshot =
  scenario.screen === "firstrun" && scenario.phase === "ready"
    ? {
        ...snapshotFor("ready", seq, scenario.modeEntry),
        original: practiceReps(null)[0].line,
        draft: practiceReps(null)[0].line,
      }
    : snapshotFor(scenario.phase, seq, scenario.modeEntry);
let prefs: Preferences = preferences();
let revision = 3;
const speech: SpeechState = speechState(scenario);
let mic = scenario.mic;
let accessibility = scenario.ax;
let screenRecording = false;
// A subscription rewriter that has not been approved for screen text yet.
const contextStatus = {
  rewriter: "claude",
  route_key: "local_cli|preview|https://localhost|claude",
  text_sharing: "ask",
  images: false,
  image_sharing: false,
};
const lib = library();
const later = (ms: number, fn: () => void) => void window.setTimeout(fn, ms);

let sessionNo = 1;
const setPhase = (phase: string) => {
  if (phase === "recording") sessionNo += 1;
  const next = practiceSnapshot(phase, ++seq);
  dictation = next.session
    ? {
        ...next,
        session: { ...next.session, session_id: `preview-${sessionNo}` },
      }
    : next;
  bus.emit("dictation-snapshot-v2", dictation);
};
// Live level feed while recording, the same way native emits capture-meter-v2.
let meterTimer = 0;
let meterSeq = 0;
function startMeter() {
  window.clearInterval(meterTimer);
  const t0 = performance.now();
  meterTimer = window.setInterval(() => {
    if (dictation.phase !== "recording" || !dictation.session) return;
    const t = (performance.now() - t0) / 1000;
    const level = Math.max(
      0.04,
      Math.min(
        1,
        0.45 + 0.3 * Math.sin(t * 5.1) + 0.2 * Math.sin(t * 12.7 + 1),
      ),
    );
    bus.emit("capture-meter-v2", {
      session: dictation.session,
      level,
      peak: Math.min(1, level + 0.1),
      clipping: false,
      elapsed_ms: Math.round(t * 1000),
      sample_timestamp_ms: Math.round(t * 1000),
      sequence: ++meterSeq,
    });
  }, 33);
}
if (dictation.phase === "recording") startMeter();

const shell = (): ShellStatus => ({
  shortcut: prefs.dictation_shortcut,
  shortcut_registered: true,
  shortcut_error: null,
  plain_shortcut_registered: false,
  prompt_shortcut_registered: false,
  mode_shortcut_error: null,
  contextual_shortcut_registered: true,
  contextual_shortcut_error: null,
  contextual_label: null,
  contextual_session: null,
  cancel_shortcut_error: null,
  panel_error: null,
  login_status: "not_registered",
  jargon_available: true,
});

// ---- providers -----------------------------------------------------------
const mixed = scenario.providers === "mixed";
const all = scenario.providers === "all";
const direct = (origin: string, model: string, stored: boolean) => ({
  snapshot: {
    profileId: model,
    origin,
    model,
    credentialStored: stored,
    credentialDeletionPending: false,
    consentRevision: stored ? 1 : 0,
    consent: stored
      ? {
          revision: 1,
          profileId: model,
          profileRevision: 1,
          origin,
          model,
          classes: ["request", "preferences"],
        }
      : null,
    inFlight: false,
    providerResponseObserved: stored,
  },
  enabled: true,
  selected: false,
  profileAvailable: true,
  error: null,
});
// Native route numbers: 0 local, 2 OpenAI, 3 OpenRouter, 4 Anthropic.
let route = 0;
const providerState = {
  openai: direct("https://api.openai.com", "gpt-6-luna", all),
  anthropic: {
    ...direct("https://api.anthropic.com", "claude-sonnet-5-5", all || mixed),
    defaultModel: "claude-sonnet-5-5",
  },
  router: {
    ...direct("https://openrouter.ai", "openai/gpt-6-luna", false),
    snapshot: {
      connection: {
        ...direct("https://openrouter.ai", "openai/gpt-6-luna", all).snapshot,
        routeDisclosure: null,
      },
      routeMetadata: {
        checkedAtUnixMs: null,
        available: null,
        imageAvailable: null,
        error: null,
      },
    },
    browserConnection: {
      phase: all ? "connected" : "idle",
      accountId: all ? "acct_preview" : null,
      error: null,
    },
  },
};
const chatgpt = {
  phase: all ? "connected" : mixed ? "signing_in" : "disconnected",
  connectedAccount: all ? "you@example.com" : null,
  planUsage: all,
  selectedModel: all ? "gpt-5" : null,
  selected: false,
  error: null as string | null,
  needsReauth: false,
};
// Preview-only fixtures: the shape of the native `CliStatus`, not real tools.
const cliFixture = (
  id: string,
  name: string,
  login: string,
  installed: boolean,
  signedIn: boolean | null,
  supportsModel = true,
) => ({
  id,
  name,
  installed,
  path: installed ? `/opt/homebrew/bin/${id}` : null,
  version: installed ? "1.0.0" : null,
  runnable: installed,
  signedIn: installed ? signedIn : null,
  login,
  supportsModel,
  model: null as string | null,
  warm: false,
});
const clis = [
  cliFixture(
    "claude",
    "Claude Code",
    "claude",
    scenario.providers !== "none",
    // Mixed: an install with no login detected still runs (API key or provider).
    all ? true : mixed ? false : null,
  ),
  cliFixture("grok", "Grok", "grok login", scenario.providers === "all", null),
  cliFixture("antigravity", "Antigravity", "agy", false, null),
  cliFixture("gemini", "Gemini CLI", "gemini", false, null),
];
let activeCliId: string | null = null;
const bundled = {
  catalog: REWRITE_CATALOG,
  snapshot: {
    schemaVersion: 1,
    selectedModelId: scenario.providers === "none" ? null : "qwen3-4b-instruct",
    loadedModelId: null,
    models: REWRITE_CATALOG.map((m, i) => ({
      id: m.id,
      installed: scenario.providers !== "none" && i === 0,
      verified: scenario.providers !== "none" && i === 0,
      error: null,
    })),
    operation: null,
    resources: {
      peakResidentBytes: 3_100_000_000,
      peakPhysicalBytes: 3_400_000_000,
      lastPressureLevel: null,
      ipEgressPolicy: "none",
      sandboxedRuntimeReady: true,
    },
    selectionError: null,
  },
  route: "bundled" as "bundled" | "local_endpoint",
  available: scenario.providers !== "none",
};

const meaning: MeaningSnapshot = {
  selected_model_id: null,
  models: [
    {
      id: "potion-base-8m-v1",
      name: "Small",
      summary: "Quick to download. Recognizes some rephrased terms",
      license: "MIT",
      download_bytes: 30_920_426,
      memory_bytes: 8_000_000,
      downloaded: false,
      state: { state: "not_downloaded" },
    },
    {
      id: "potion-base-32m-v1",
      name: "Large",
      summary: "Recognizes more rephrased terms than Small",
      license: "MIT",
      download_bytes: 130_703_606,
      memory_bytes: 32_000_000,
      downloaded: false,
      state: { state: "not_downloaded" },
    },
  ],
};

// ---- Ollama / LM Studio (the host probes them when Providers > Local is shown) ----
const SERVER_MODELS = {
  ollama: [
    { id: "qwen2.5:3b" },
    { id: "llama3.2:latest" },
    { id: "gemma3:4b" },
  ],
  lmstudio: [{ id: "qwen2.5-7b-instruct" }, { id: "qwen2-vl-7b-instruct" }],
};
// A server the preview "started": Start Ollama / Start LM Studio flips it to running.
const started = new Set<string>();
let localConnection: {
  schemaVersion: number;
  generation: number;
  probing: boolean;
  profile: object | null;
  probe: object | null;
} = {
  schemaVersion: 1,
  generation: 1,
  probing: false,
  profile: null,
  probe: null,
};
type PreviewServer = {
  name: string;
  runtime: "ollama" | "lm_studio" | null;
  origin: string;
  state: "running" | "stopped" | "not_installed";
  installed: boolean;
  canStart: boolean;
  models: { id: string }[];
  recommended: string | null;
  pullCommand: string | null;
};
function previewServer(
  runtime: "ollama" | "lm_studio",
  models: PreviewServer["models"],
  state: PreviewServer["state"],
): PreviewServer {
  const ollama = runtime === "ollama";
  const recommended = ollama ? "qwen2.5:3b" : "qwen2.5-3b-instruct";
  return {
    name: ollama ? "Ollama" : "LM Studio",
    runtime,
    origin: ollama ? "http://127.0.0.1:11434" : "http://127.0.0.1:1234",
    state,
    installed: state !== "not_installed",
    canStart: state === "stopped",
    models: state === "running" ? models : [],
    recommended,
    pullCommand: ollama
      ? `ollama pull ${recommended}`
      : `lms get ${recommended}`,
  };
}
function discoverLocal(origin: string | null) {
  const known = scenario.servers;
  if (origin) {
    if (!/^http:\/\/(127\.0\.0\.1|localhost|\[::1\])(:\d+)?\/?$/.test(origin))
      throw "Use an address on this Mac, like http://127.0.0.1:1234.";
    if (known === "none" || known === "stopped") return { servers: [] };
    return {
      servers: [
        {
          name: "Local server",
          runtime: null,
          origin,
          state: "running",
          installed: false,
          canStart: false,
          models: [{ id: "custom-model" }],
          recommended: null,
          pullCommand: null,
        } satisfies PreviewServer,
      ],
    };
  }
  const state = (name: "ollama" | "lm_studio"): PreviewServer["state"] => {
    if (known === "none") return "not_installed";
    if (known === "stopped" && !started.has(name)) return "stopped";
    if (name === "lm_studio" && known !== "both" && known !== "stopped")
      return "not_installed";
    return "running";
  };
  return {
    servers: [
      previewServer(
        "ollama",
        known === "empty" ? [] : SERVER_MODELS.ollama,
        state("ollama"),
      ),
      previewServer("lm_studio", SERVER_MODELS.lmstudio, state("lm_studio")),
    ],
  };
}
function connectLocal(c: {
  origin: string;
  model: string;
  output_tokens: number;
  protocol: string;
}) {
  localConnection = {
    schemaVersion: 1,
    generation: localConnection.generation + 1,
    probing: false,
    profile: {
      profileId: "00000000-0000-4000-8000-000000000001",
      revision: 1,
      origin: c.origin,
      model: c.model,
      outputTokens: c.output_tokens,
      routeConsentReference: "preview",
      protocol: c.protocol,
    },
    probe: { fingerprint: "preview", protocol: "openai-compatible-v1" },
  };
  // Connecting makes the server the rewriter and drops the downloaded model.
  (bundled.snapshot as { selectedModelId: string | null }).selectedModelId =
    null;
  bundled.route = "local_endpoint";
  bundled.available = true;
  route = 0;
  bus.emit("local-connection-v1", localConnection);
  bus.emit("bundled-status-v1", bundled);
  return localConnection;
}
function disconnectLocal() {
  localConnection = {
    ...localConnection,
    generation: localConnection.generation + 1,
    probe: null,
  };
  bundled.available = false;
  bus.emit("local-connection-v1", localConnection);
  bus.emit("bundled-status-v1", bundled);
  return localConnection;
}

// ---- model download simulation ------------------------------------------
function download(id: string) {
  const model = speech.catalog.find((m) => m.id === id);
  if (!model) return;
  speech.status.operation = { modelId: id, phase: "downloading" };
  speech.busy = true;
  let done = 0;
  const step = window.setInterval(() => {
    done = Math.min(model.downloadBytes, done + model.downloadBytes / 24);
    bus.emit("model-progress-v1", {
      modelId: id,
      phase: "downloading",
      completedBytes: done,
      totalBytes: model.downloadBytes,
    });
    if (done >= model.downloadBytes) {
      window.clearInterval(step);
      const row = speech.status.models.find((m) => m.id === id);
      if (row)
        Object.assign(row, { installed: true, verified: true, error: null });
      // Like the native host: a finished download is selected and loaded.
      speech.status.selectedModelId = id;
      speech.status.loadedModelId = id;
      speech.status.operation = null;
      speech.busy = false;
      bus.emit("model-result-v1", { ok: true });
    }
  }, 120);
}

// "mixed" shows a download frozen mid-way so a still screenshot has a progress bar.
if (scenario.models === "mixed") {
  const base = SPEECH_CATALOG.find((m) => m.id === "whisper-medium")!;
  window.setInterval(() => {
    if (speech.status.operation?.modelId === base.id)
      bus.emit("model-progress-v1", {
        modelId: base.id,
        phase: "downloading",
        completedBytes: base.downloadBytes * 0.42,
        totalBytes: base.downloadBytes,
      });
  }, 400);
}
// ---- the global dictation shortcut -------------------------------------
// The real hotkey is global (it never reaches the page). Here Alt+Space held in
// the page stands in for it, and on release the transcript is typed into the
// focused field the way the in-app fast path does (execCommand insertText).
if (scenario.screen === "firstrun") {
  let alt = false;
  let space = false;
  let p = false;
  let holding = false;
  const sync = () => {
    if (alt && (space || p) && !holding) {
      holding = true;
      heldEntry = p ? "prompt" : null;
      setPhase("recording");
      startMeter();
    } else if (holding && !(alt && (space || p))) {
      holding = false;
      setPhase("transcribing");
      later(1100, () => {
        const field = practiceField();
        if (field && document.activeElement === field)
          document.execCommand("insertText", false, practiceLine() ?? ORIGINAL);
        setPhase("ready");
      });
    }
  };
  const key = (down: boolean) => (event: KeyboardEvent) => {
    if (event.key === "Alt") alt = down;
    else if (event.code === "Space") space = down;
    else if (event.code === "KeyP") p = down;
    else return;
    if (event.code === "Space" || (event.code === "KeyP" && alt))
      event.preventDefault();
    sync();
  };
  window.addEventListener("keydown", key(true), true);
  window.addEventListener("keyup", key(false), true);
  window.addEventListener("blur", () => {
    alt = false;
    space = false;
    p = false;
    sync();
  });
}

// ---- rewrite (composition) --------------------------------------------
const rewriteFor = () =>
  PRACTICE_REWRITES[practiceField()?.dataset.practiceKind ?? "message"] ??
  PRACTICE_REWRITES.message;
let compositionSeq = 1;
// The view must echo the session it was composed for; the UI ignores a
// mismatch exactly as in the app.
const compositionView = (
  phase: "composing" | "review",
  sequence: number,
  session: typeof SESSION = SESSION,
) => ({
  remote_preview: null,
  remote_error: null,
  session,
  sequence,
  phase,
  review:
    phase === "review"
      ? {
          final_text: rewriteFor(),
          result: { status: "proposed", text: rewriteFor() },
          choices: [],
          addition_spans: [],
        }
      : null,
  error: null,
  input: null,
  auto_deliver: false,
});
let composition: ReturnType<typeof compositionView> | null =
  scenario.rewrite === "done"
    ? compositionView("review", compositionSeq)
    : null;

const none = () => null;
const sessionOf = (args: Args) =>
  (cmd(args) as { session?: typeof SESSION }).session ?? SESSION;
const reject = (message: string) => Promise.reject(new Error(message));

// Keyed providers behave like the native hosts: select, set a key, then grant consent.
type Keyed = { snapshot: object | null; selected: boolean; enabled: boolean };
function keyed(state: Keyed, routeId: number, args: Args) {
  const c = cmd(args);
  const snap = state.snapshot as { connection?: object } | null;
  const conn = (snap?.connection ?? snap) as {
    credentialStored: boolean;
    consent: unknown;
    consentRevision: number;
    origin: string;
    model: string;
  } | null;
  if (c.kind === "select") {
    state.selected = true;
    state.enabled = true;
    route = routeId;
  } else if (conn && (c.kind === "set_key" || c.kind === "restore_key")) {
    conn.credentialStored = true;
    conn.consent = null;
  } else if (conn && c.kind === "grant_consent") {
    conn.consent = {
      revision: ++conn.consentRevision,
      origin: conn.origin,
      model: conn.model,
      classes: c.classes,
    };
  } else if (conn && c.kind === "revoke_consent") {
    conn.consent = null;
  } else if (conn && c.kind === "set_model") {
    // Consent was granted for one model, so choosing another ends it.
    conn.model = c.model as string;
    conn.consent = null;
  } else if (c.kind === "test_connection") {
    // A preview build makes no network request, so it never reports a success.
    return {
      ok: false,
      provider: "Preview",
      model: conn?.model ?? "",
      reportedModel: null,
      latencyMs: 0,
      httpStatus: null,
      message: "Preview build: no request is made, so nothing was tested.",
    };
  } else if (c.kind === "list_models") {
    // Stands in for the account's own model list (one GET when asked).
    return [
      {
        id: "claude-haiku-5-5",
        displayName: "Claude Haiku 5.5",
        lifecycle: "active",
      },
      {
        id: "claude-sonnet-5-5",
        displayName: "Claude Sonnet 5.5",
        lifecycle: "active",
      },
      {
        id: "claude-sonnet-4-6",
        displayName: "Claude Sonnet 4.6",
        lifecycle: "active",
      },
    ];
  } else if (conn && c.kind === "disconnect") {
    conn.credentialStored = false;
    conn.consent = null;
    state.selected = false;
    if (route === routeId) route = 0;
  }
  return state;
}

const handlers: Record<string, Handler> = {
  practice_ipc: () => ({
    outcome: "accepted",
    snapshot: {
      schema_version: "1",
      scope: "synthetic",
      session: null,
      generation: 0,
      event_sequence: 0,
      monotonic_time_ms: 0,
      phase: "idle",
      original: null,
    },
  }),
  dictation_ipc: (args) => {
    const { command } = JSON.parse(String(args.payload)) as {
      command: { kind: string };
    };
    switch (command.kind) {
      case "start":
        // A button click is plain: only the (simulated) Prompt key carries a receipt.
        heldEntry = scenario.modeEntry;
        setPhase("recording");
        startMeter();
        break;
      case "stop":
        setPhase("transcribing");
        later(1400, () => setPhase("ready"));
        break;
      case "cancel":
        setPhase("cancelled");
        break;
      case "dismiss":
        setPhase("idle");
        break;
      case "retry":
        setPhase("transcribing");
        later(1200, () => setPhase("ready"));
        break;
      case "edit_draft": {
        const text = (command as unknown as { text: string }).text;
        dictation = { ...dictation, draft: text, event_sequence: ++seq };
        break;
      }
    }
    return { outcome: "accepted", snapshot: dictation };
  },
  speech_ipc: (args) => {
    const c = cmd(args) as { kind: string; id?: string };
    if (c.kind === "download" && c.id) download(c.id);
    if (c.kind === "select" && c.id) {
      speech.status.selectedModelId = c.id;
      speech.status.loadedModelId = c.id;
      later(300, () => bus.emit("model-result-v1", { ok: true }));
    }
    if (c.kind === "remove" && c.id) {
      const row = speech.status.models.find((m) => m.id === c.id);
      if (row)
        Object.assign(row, { installed: false, verified: false, error: null });
      if (speech.status.selectedModelId === c.id)
        speech.status.selectedModelId = null;
    }
    if (c.kind === "cancel") {
      speech.status.operation = null;
      speech.busy = false;
      return { cancelled: true };
    }
    return speech;
  },
  shortcut_capture: none,
  input_devices: () => [
    { id: "builtin", name: "MacBook Pro Microphone", isDefault: true },
    { id: "usb", name: "Shure MV7", isDefault: false },
    { id: "airpods", name: "AirPods Pro", isDefault: false },
  ],
  settings_ipc: (args) => {
    const c = cmd(args) as { kind: string; preferences?: Preferences };
    if (c.kind === "save" && c.preferences) {
      prefs = c.preferences;
      revision += 1;
    }
    if (c.kind === "reset") prefs = preferences();
    const snapshot = {
      preferences: prefs,
      revision,
      persistent: true,
      error: null,
    };
    if (c.kind === "save") bus.emit("settings-changed-v1", snapshot);
    return snapshot;
  },
  shell_status: shell,
  setup_permission_status: () => ({
    microphone: mic,
    accessibility,
    paste_refused: !accessibility && scenario.axflow !== "none",
    screen_recording: screenRecording,
    context: contextStatus,
  }),
  setup_request_permission: (args) => {
    if (args.kind === "microphone" && mic !== "denied") mic = "granted";
    // axflow models a grant macOS has not applied to this process yet.
    if (args.kind === "accessibility" && scenario.axflow === "none")
      accessibility = true;
    if (args.kind === "screen_recording") screenRecording = true;
    return {
      microphone: mic,
      accessibility,
      paste_refused: !accessibility && scenario.axflow !== "none",
      screen_recording: screenRecording,
      context: contextStatus,
    };
  },
  setup_relaunch: () => {
    later(400, () => window.location.reload());
    return null;
  },
  insertion_ipc: (args) => {
    const c = cmd(args) as { kind: string };
    const view = {
      output_revision: 1,
      session: SESSION,
      destination: {
        adapter: "accessibility",
        display_name: "Notes",
        qualified: true,
        selection_replacement_required: false,
        reason: "qualified",
      },
      selection_preview: null,
      receipt: null,
      reason_message: "",
      permission_granted: accessibility,
      can_insert: accessibility,
    };
    if (c.kind === "prepare") return { token: "preview-token" };
    return view;
  },
  phrase_ipc: (args) => {
    const c = cmd(args) as { kind: string; request?: { input?: string } };
    if (c.kind === "sample") return samplePhrase();
    if (c.kind === "preview")
      return {
        result: {
          schemaVersion: 1,
          libraryEpoch: 4,
          normalizationVersion: "1",
          outcome: "unchanged",
          original: c.request?.input ?? "",
          mappedText: c.request?.input ?? "",
          trigger: null,
          expanded: null,
          candidates: [],
          mustReview: false,
          canAutoInsert: false,
        },
        warnings: [],
      };
    return { snapshot: dictation, result: null };
  },
  library_ipc: (args) => {
    const c = cmd(args) as { kind: string };
    if (c.kind === "list") return lib;
    if (c.kind === "history") return [];
    if (c.kind === "preview")
      return reject("Preview is not available in the browser harness.");
    return lib;
  },
  history_ipc: (args) => {
    const c = cmd(args) as { kind: string; id?: string };
    const entries = historyEntries(scenario);
    const status = {
      enabled: true,
      retention: "seven_days",
      effective_max_age_ms: 604800000,
      generation: 1,
      count: entries.length,
      clock_rollback: false,
    };
    if (c.kind === "read") {
      const i = Math.max(
        0,
        entries.findIndex((e) => e.id === c.id),
      );
      return {
        kind: "record",
        record: { summary: entries[i], text: HISTORY_TEXT[i] },
        generation: 1,
      };
    }
    if (c.kind === "list" || c.kind === "reopen")
      return {
        kind: "page",
        page: {
          status,
          entries: entries.map((summary, i) => ({
            summary,
            snippet: previewSnippet(HISTORY_TEXT[i] ?? ""),
          })),
          next_offset: null,
        },
      };
    return { kind: "changed", status };
  },
  // Term matching: download simulates progress, select loads at once.
  meaning_ipc: (args) => {
    const c = cmd(args) as { kind: string; id?: string | null };
    const row = meaning.models.find((m) => m.id === c.id);
    const publish = () => bus.emit("meaning-status-v1", meaning);
    if (c.kind === "select") {
      meaning.selected_model_id = row?.downloaded ? row.id : null;
      for (const m of meaning.models)
        m.state = {
          state:
            m.id === meaning.selected_model_id
              ? "ready"
              : m.downloaded
                ? "downloaded"
                : "not_downloaded",
        };
    }
    if (c.kind === "remove" && row) {
      row.downloaded = false;
      row.state = { state: "not_downloaded" };
      if (meaning.selected_model_id === row.id)
        meaning.selected_model_id = null;
    }
    if (c.kind === "download" && row)
      return new Promise((resolve) => {
        let done = 0;
        const total = row.download_bytes;
        const step = window.setInterval(() => {
          done = Math.min(total, done + total / 12);
          row.state = {
            state: "downloading",
            completed_bytes: done,
            total_bytes: total,
          };
          publish();
          if (done < total) return;
          window.clearInterval(step);
          row.downloaded = true;
          row.state = { state: "downloaded" };
          publish();
          resolve(meaning);
        }, 120);
      });
    return meaning;
  },
  // Live fake: download resolves when the simulated transfer finishes.
  bundled_ipc: (args) => {
    const c = JSON.parse(text(args.payload, "{}")) as {
      kind: string;
      id?: string;
    };
    const snapshot = bundled.snapshot as {
      selectedModelId: string | null;
      operation: { modelId: string; phase: string } | null;
      models: { id: string; installed: boolean; verified: boolean }[];
    };
    const row = snapshot.models.find((m) => m.id === c.id);
    const model = REWRITE_CATALOG.find((m) => m.id === c.id);
    if (c.kind === "select" && row?.installed) {
      snapshot.selectedModelId = row.id;
      route = 0;
    }
    if (c.kind === "remove" && row) {
      Object.assign(row, { installed: false, verified: false });
      if (snapshot.selectedModelId === row.id) snapshot.selectedModelId = null;
    }
    if (c.kind === "download" && row && model)
      return new Promise((resolve) => {
        snapshot.operation = { modelId: row.id, phase: "downloading" };
        let done = 0;
        const step = window.setInterval(() => {
          done = Math.min(model.downloadBytes, done + model.downloadBytes / 24);
          bus.emit("bundled-progress-v1", {
            modelId: row.id,
            phase: "downloading",
            completedBytes: done,
            totalBytes: model.downloadBytes,
          });
          if (done < model.downloadBytes) return;
          window.clearInterval(step);
          Object.assign(row, { installed: true, verified: true });
          snapshot.operation = null;
          resolve(bundled);
        }, 120);
      });
    return bundled;
  },
  chatgpt_ipc: (args) => {
    if (args.action === "models")
      return [
        { slug: "gpt-5", display_name: "GPT-5" },
        { slug: "gpt-5-mini", display_name: "GPT-5 mini" },
      ];
    // Presence only, like the native host: a preview sign-in is never damaged.
    if (args.action === "saved")
      return { saved: chatgpt.phase === "connected", needsReauth: false };
    if (args.action === "test")
      return {
        ok: false,
        provider: "Preview",
        model: chatgpt.selectedModel ?? "",
        reportedModel: null,
        latencyMs: 0,
        httpStatus: null,
        message: "Preview build: no request is made, so nothing was tested.",
      };
    // Signing in, choosing a model and signing out behave like the native host.
    if (args.action === "connect") {
      chatgpt.phase = "connected";
      chatgpt.connectedAccount = "you@example.com";
      chatgpt.planUsage = true;
    } else if (args.action === "select") {
      chatgpt.selectedModel = text(args.model, "gpt-5");
      route = 5;
    } else if (args.action === "sign_out") {
      chatgpt.phase = "disconnected";
      chatgpt.connectedAccount = null;
      chatgpt.planUsage = false;
      chatgpt.selectedModel = null;
      if (route === 5) route = 0;
    }
    return { ...chatgpt, selected: route === 5 && chatgpt.planUsage };
  },
  local_cli_ipc: (args) => {
    if (args.action === "status" || args.action === "recheck") return clis;
    if (args.action === "await_warm") return args.provider === "claude";
    if (args.action === "route") return route;
    if (args.action === "active") return route >= 6 ? activeCliId : null;
    if (args.action === "set_model") {
      const target = clis.find((item) => item.id === args.provider);
      if (target) target.model = text(args.model, "") || null;
      return null;
    }
    if (args.action === "select") {
      route = 6;
      activeCliId = text(args.provider, "") || "claude";
      return null;
    }
    if (args.action === "test") {
      return args.provider === "grok"
        ? { ok: true, reply: "ready", millis: 7400 }
        : { ok: true, reply: "OK", millis: 812, warm: true };
    }
    return null;
  },
  direct_ipc: (args) => keyed(providerState.openai, 2, args),
  anthropic_ipc: (args) => keyed(providerState.anthropic, 4, args),
  router_ipc: (args) => keyed(providerState.router, 3, args),
  profile_ipc: () => ({
    snapshot: { revision: 1, versions: [] },
    resolved: {
      values: {
        level: "medium",
        perspective: "software_engineer",
        custom_role_id: null,
        intent: "prompt",
        tone: "direct",
        format: "preserve",
        length: "concise",
        locale: "en-US",
      },
      style: {
        tone: "direct",
        format: "preserve",
        length: "concise",
        locale: "en-US",
        tone_source: { source: "personal", id: "default", revision: 1 },
        format_source: { source: "personal", id: "default", revision: 1 },
        length_source: { source: "personal", id: "default", revision: 1 },
        locale_source: { source: "personal", id: "default", revision: 1 },
      },
      receipt: null,
      intent_source: "personal_default",
    },
  }),
  recognition_ipc: () => ({
    kind: "settings",
    snapshot: { revision: 1, config: { enabled: true, hints: [] } },
    session_receipt: null,
    session: null,
    cleanup_eligible: false,
    draft_kind: null,
  }),
  model_availability_ipc: () => ({
    speech_model: speech.status.selectedModelId,
    text_profile: null,
    vision_profile: null,
    connection: "disconnected",
    quota: "unknown",
    features: [],
  }),
  capability_registry_ipc: () => ({
    notice: null,
    epoch: 1,
    suspended: false,
    destinations: [],
    active: null,
    rows: [],
    fresh_for_seconds: 0,
    preview: null,
  }),
  diagnostics_ipc: () => ({
    enabled: false,
    event_count: 0,
    storage_error: false,
    preview: null,
    recipes: [],
  }),
  // Contextual-source panes: all "off", the state a user sees by default.
  selection_ipc: (args) => ({
    context: {
      sequence: 1,
      session: sessionOf(args),
      phase: "off",
      preview: null,
      error: null,
      error_message: null,
    },
    connection: null,
    consent_granted: false,
    source_qualified: false,
    unavailable_reason: null,
  }),
  window_ipc: (args) => ({
    context: {
      sequence: 1,
      session: sessionOf(args),
      phase: "off",
      preview: null,
      error: null,
      error_message: null,
    },
    connection: null,
    consent_granted: false,
    source_qualified: false,
    unavailable_reason: null,
  }),
  reply_ipc: (args) => ({
    snapshot: dictation,
    context: {
      session: sessionOf(args),
      sequence: 1,
      phase: "off",
      source: null,
      stance: "unspecified",
      custom_stance: null,
      notice: "",
      copy_only: false,
    },
    connection: null,
    consent_granted: false,
    native_source_available: false,
  }),
  ocr_ipc: () => ({
    snapshot: dictation,
    view: { phase: "off", preview: null, error: null },
    requested: false,
    armed: false,
    source_qualified: false,
    notice: "",
  }),
  screenshot_ipc: () => ({
    snapshot: dictation,
    preview: null,
    grant_proposal: null,
    consent_granted: false,
    requested: false,
    notice: "",
    reply_stance: null,
  }),
  preparation_ipc: (args) => ({
    session: sessionOf(args),
    sequence: 1,
    mode: "off",
    status: "off",
    candidates: [],
    plan: null,
    scope: null,
    notice: "",
    phrase_version: null,
    binding_saved: false,
  }),
  invocation_ipc: (args) => ({
    session: sessionOf(args),
    invocation: { review: null, receipt: null },
    profile_path: null,
    executable_selected: false,
    skill_review: null,
    notice: "",
  }),
  composition_ipc: (args) => {
    const c = cmd(args) as { kind: string; session?: typeof SESSION };
    if (c.kind === "compose" || c.kind === "retry") {
      const session = c.session ?? SESSION;
      composition = compositionView("composing", ++compositionSeq, session);
      // rewrite=stall: the rewriter never answers (exercises the 20 s fallback).
      if (scenario.rewrite !== "stall")
        later(1500, () => {
          composition = compositionView("review", ++compositionSeq, session);
          bus.emit("composition-status-v1", composition);
        });
      return composition;
    }
    if (c.kind === "get")
      return composition?.session.session_id === c.session?.session_id
        ? composition
        : null;
    if (c.kind === "connection") return localConnection;
    if (c.kind === "discover_local")
      return new Promise((resolve, reject) =>
        later(500, () => {
          try {
            resolve(
              discoverLocal((c as { origin?: string | null }).origin ?? null),
            );
          } catch (error) {
            reject(error);
          }
        }),
      );
    if (c.kind === "start_local_runtime")
      return new Promise((resolve) =>
        later(800, () => {
          started.add((c as unknown as { runtime: string }).runtime);
          resolve({ started: true });
        }),
      );
    if (c.kind === "test_local")
      return new Promise((resolve) =>
        later(400, () =>
          // A preview build makes no request, so it never reports a success.
          resolve({
            ok: false,
            provider: "Preview",
            model: "",
            reportedModel: null,
            latencyMs: 0,
            httpStatus: null,
            message:
              "Preview build: no request is made, so nothing was tested.",
          }),
        ),
      );
    if (c.kind === "connect")
      return connectLocal(c as unknown as Parameters<typeof connectLocal>[0]);
    if (c.kind === "disconnect") return disconnectLocal();
    return null;
  },
  portability_ipc: (args) => (cmd(args).kind === "export" ? false : null),
  dry_run_available: () => false,
  update_recovery_ipc: () => ({
    epoch: 1,
    qualified: false,
    preview: null,
    notice:
      "Automatic updates are not available in this build. Update by rebuilding from source.",
  }),
};
void DRAFT;

export async function dispatch(command: string, args: Args): Promise<unknown> {
  const handler = handlers[command];
  if (!handler) {
    const missing = ((
      window as unknown as { __previewMissing?: string[] }
    ).__previewMissing ??= []);
    if (!missing.includes(command)) {
      missing.push(command);
      console.warn(`[preview] command not mocked: ${command}`, args);
    }
    return Promise.reject(
      new Error(`Not available in the browser preview: ${command}`),
    );
  }
  return handler(args);
}

/** Mirrors jargon-vault history::snippet: first line, 80 chars, then an ellipsis. */
function previewSnippet(text: string): string {
  const line = (text.split("\n")[0] ?? "").trim().replace(/\s+/g, " ");
  return line.length <= 80 ? line : `${line.slice(0, 80).trimEnd()}…`;
}
