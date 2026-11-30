// URL scheme for the browser preview. Every param is optional.
//   ?preview                         index of all states
//   &screen=main|firstrun            default main
//   &page=general|jargon|code-phrases|history|models|setup-health|providers|advanced|about
//   &step=0..7                       first-run step (implies screen=firstrun)
//   &overlay=[prompt-|command-]starting|loading|listening|limit|transcribing|rewriting|inserted|inserted-note|copied|copied-reason|review|cancelled|error|demo|idle
//                                    overlay frame only (demo plays the full sequence, idle = hidden; the
//                                    prompt-/command- prefix sets the session mode, i.e. the bar color)
//   &phase=idle|recording|transcribing|ready|failed|cancelled    dictation state behind the main window
//   &entry=plain|prompt              synthetic native session-entry receipt
//   &theme=light|dark                forces the colour scheme (default: system)
//   &mic=granted|denied|not_requested|unavailable
//   &ax=granted|off
//   &models=mixed|none|ready         speech model catalog state
//   &providers=mixed|none|all        rewrite provider state
//   &history=full|empty              saved history
//   &servers=both|ollama|empty|stopped|none  Ollama / LM Studio answers (stopped: installed, not running)
//   &zoom=2                          overlay only: pixel-scale the frame
//   &axflow=stale|relaunched         first run: Accessibility asked but still untrusted
//   &rewrite=ready|done|stall              first run: a saved rewrite provider / a finished rewrite
import { FIRST_RUN_STEPS as FIRST_RUN_FLOW } from "../firstRunLogic";
type PreviewScreen = "main" | "firstrun" | "overlay" | "index";
type Mic = "granted" | "denied" | "not_requested" | "unavailable";
export interface Scenario {
  screen: PreviewScreen;
  page: string;
  step: number;
  overlay: string | null;
  phase: string;
  modeEntry: "plain" | "prompt" | null;
  theme: "light" | "dark" | null;
  mic: Mic;
  ax: boolean;
  models: "mixed" | "none" | "ready";
  providers: "mixed" | "none" | "all";
  history: "full" | "empty";
  servers: "both" | "ollama" | "empty" | "stopped" | "none";
  zoom: number;
  axflow: "none" | "stale" | "relaunched";
  rewrite: "none" | "ready" | "done" | "stall";
}
export const OVERLAY_STATES = [
  "starting",
  "loading",
  "listening",
  "limit",
  "transcribing",
  "inserted",
  "inserted-note",
  "prompt-listening",
  "prompt-rewriting",
  "prompt-inserted",
  "command-listening",
  "command-rewriting",
  "command-inserted",
  "copied",
  "copied-reason",
  "review",
  "cancelled",
  "error",
  "demo",
  "prompt-demo",
  "command-demo",
] as const;
export const PAGES = [
  "general",
  "jargon",
  "code-phrases",
  "history",
  "models",
  "setup-health",
  "providers",
  "advanced",
  "about",
] as const;
// Count from the real flow, so a new step never strands the preview.
export const FIRST_RUN_STEPS = FIRST_RUN_FLOW.length;
const oneOf = <T extends string>(
  value: string | null,
  all: readonly T[],
  fallback: T,
) => (all.includes(value as T) ? (value as T) : fallback);
function readScenario(search = window.location.search): Scenario {
  const q = new URLSearchParams(search);
  const overlay = q.get("overlay");
  const screen: PreviewScreen = overlay
    ? "overlay"
    : q.get("screen") === "firstrun" || q.has("step")
      ? "firstrun"
      : q.has("screen") || q.has("page") || q.has("phase")
        ? "main"
        : "index";
  const firstrun = screen === "firstrun";
  const step = Math.min(
    FIRST_RUN_STEPS - 1,
    Math.max(0, Number(q.get("step")) || 0),
  );
  return {
    screen,
    modeEntry:
      q.get("entry") === "plain"
        ? "plain"
        : q.get("entry") === "prompt"
          ? "prompt"
          : null,
    page: q.get("page") ?? "general",
    step,
    overlay,
    phase: oneOf(
      q.get("phase"),
      ["idle", "recording", "transcribing", "ready", "failed", "cancelled"],
      "idle",
    ),
    theme:
      q.get("theme") === "dark"
        ? "dark"
        : q.get("theme") === "light"
          ? "light"
          : null,
    mic: oneOf(
      q.get("mic"),
      ["granted", "denied", "not_requested", "unavailable"],
      firstrun && step <= 1 ? "not_requested" : "granted",
    ),
    ax: q.has("ax")
      ? q.get("ax") === "granted"
      : q.has("axflow")
        ? false
        : !firstrun || step > 3,
    models: oneOf(
      q.get("models"),
      ["mixed", "none", "ready"],
      firstrun
        ? step > 2
          ? "ready"
          : "none"
        : (q.get("page") ?? "general") === "models"
          ? "mixed"
          : "ready",
    ),
    providers: oneOf(q.get("providers"), ["mixed", "none", "all"], "mixed"),
    history: oneOf(q.get("history"), ["full", "empty"], "full"),
    servers: oneOf(
      q.get("servers"),
      ["both", "ollama", "empty", "stopped", "none"],
      "both",
    ),
    zoom: Math.max(1, Number(q.get("zoom")) || 1),
    axflow: oneOf(q.get("axflow"), ["none", "stale", "relaunched"], "none"),
    rewrite: oneOf(
      q.get("rewrite"),
      ["none", "ready", "done", "stall"],
      "none",
    ),
  };
}
export const scenario: Scenario = readScenario();
