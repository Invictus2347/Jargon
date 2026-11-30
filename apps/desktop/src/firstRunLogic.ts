// Pure first-run rules: step order, resume, the Accessibility relaunch fix and
// rewrite-provider ordering. No React or Tauri imports, so node:test can load it.
import { claudeReady } from "./providerPolicy";

export const FIRST_RUN_STEPS = [
  "hook",
  "microphone",
  "model",
  "accessibility",
  "modes",
  "rewrite",
  "practice",
  "ready",
] as const;
export type FirstRunStep = (typeof FIRST_RUN_STEPS)[number];

type Store = Pick<Storage, "getItem" | "setItem" | "removeItem">;
const STEP_KEY = "jargon.first-run.step";
const AX_KEY = "jargon.first-run.accessibility";
const PERSONA_KEY = "jargon.first-run.persona";
const STAT_KEY = "jargon.first-run.stat";
const SEND_KEY = "jargon.first-run.send-choice";

const safe = <T>(run: () => T, fallback: T): T => {
  try {
    return run();
  } catch {
    return fallback;
  }
};

/** The step to resume at (after a relaunch, or when setup is reopened). */
export function savedStep(store: Store | null): number {
  const raw = safe(() => store?.getItem(STEP_KEY) ?? null, null);
  const step = Number(raw);
  return raw !== null && Number.isInteger(step)
    ? Math.min(Math.max(step, 0), FIRST_RUN_STEPS.length - 1)
    : 0;
}
export function saveStep(store: Store | null, step: number) {
  safe(() => store?.setItem(STEP_KEY, String(step)), undefined);
}

/** What we remember about the Accessibility request across a relaunch. */
export interface AccessibilityAttempt {
  requestedAt: number | null;
  relaunched: boolean;
}
export function savedAttempt(store: Store | null): AccessibilityAttempt {
  const raw = safe(() => store?.getItem(AX_KEY) ?? null, null);
  const parsed = safe(
    () => (raw ? (JSON.parse(raw) as Partial<AccessibilityAttempt>) : {}),
    {} as Partial<AccessibilityAttempt>,
  );
  return {
    requestedAt:
      typeof parsed.requestedAt === "number" ? parsed.requestedAt : null,
    relaunched: parsed.relaunched === true,
  };
}
export function saveAttempt(store: Store | null, next: AccessibilityAttempt) {
  safe(() => store?.setItem(AX_KEY, JSON.stringify(next)), undefined);
}
export function clearProgress(store: Store | null) {
  safe(() => {
    store?.removeItem(STEP_KEY);
    store?.removeItem(AX_KEY);
    store?.removeItem(STAT_KEY);
    store?.removeItem(SEND_KEY);
  }, undefined);
}

/**
 * The user answered the hotkey-sending question with "Ask me each time". Only
 * remembered so the last step does not ask again; the permission itself is the
 * saved `auto_send` preference.
 */
export function savedAskEachTime(store: Store | null): boolean {
  return safe(() => store?.getItem(SEND_KEY) === "ask", false);
}
export function saveAskEachTime(store: Store | null, ask: boolean) {
  safe(
    () => (ask ? store?.setItem(SEND_KEY, "ask") : store?.removeItem(SEND_KEY)),
    undefined,
  );
}

/** What the user mostly writes; the hero and practice examples follow it. */
export const PERSONAS = ["prompts", "messages", "email"] as const;
export type Persona = (typeof PERSONAS)[number];
export function savedPersona(store: Store | null): Persona | null {
  const raw = safe(() => store?.getItem(PERSONA_KEY) ?? null, null);
  return PERSONAS.includes(raw as Persona) ? (raw as Persona) : null;
}
export function savePersona(store: Store | null, persona: Persona) {
  safe(() => store?.setItem(PERSONA_KEY, persona), undefined);
}

/** Typing speed the "time saved" claim is measured against. */
export const TYPING_WPM = 40;

/**
 * The lesson payoff, always in Jargon's favour: fillers cut, words cleaned up,
 * and seconds saved versus typing the finished text at 40 wpm. Time saved is
 * only reported when it is real; a raw speaking wpm is never shown.
 */
export function lessonStat(
  reps: {
    said: string;
    wrote: string;
    seconds: number;
    rewritten: boolean;
    kind?: string;
  }[],
  preferKind?: string,
) {
  let fillers = 0;
  let words = 0;
  let saved = 0;
  // The strongest before/after: the user's own writing type if it was rewritten,
  // else most fillers cut, then the biggest shrink.
  let best: { said: string; wrote: string } | null = null;
  let bestScore = -1;
  for (const rep of reps) {
    const written = rep.wrote.split(/\s+/).filter(Boolean).length;
    words += written;
    if (!rep.rewritten) continue;
    const cut = rep.said.split(/\s+/).filter(isFiller).length;
    const score =
      (preferKind && rep.kind === preferKind ? 1e9 : 0) +
      cut * 1000 +
      Math.max(0, rep.said.length - rep.wrote.length);
    if (score > bestScore) {
      bestScore = score;
      best = { said: rep.said, wrote: rep.wrote };
    }
    fillers += cut;
    // Unmeasured takes (no recording timestamps) add words but never time saved.
    if (Number.isFinite(rep.seconds))
      saved += (written / TYPING_WPM) * 60 - rep.seconds;
  }
  if (!reps.length) return null;
  return {
    reps: reps.length,
    fillers,
    words,
    saved: saved >= 1 ? Math.round(saved) : null,
    best,
  };
}
export type LessonStat = NonNullable<ReturnType<typeof lessonStat>>;

/** Practice rep scripts; the lesson picks three of them for the persona. */
export const PRACTICE_REPS = {
  message: {
    kind: "message",
    app: "Messages",
    line: "hey so I'm gonna be like ten minutes late, uh, traffic is bad, start without me",
  },
  prompt: {
    kind: "prompt",
    app: "Editor",
    line: "um so the login page breaks with Google sign-in, can you like find out why and add a test",
  },
  email: {
    kind: "email",
    app: "Mail",
    line: "um can you tell Sam the March invoice is like still unpaid and uh we need it by Friday",
  },
  own: { kind: "own", app: "Notes", line: "" },
} as const;
export type PracticeRep = (typeof PRACTICE_REPS)[keyof typeof PRACTICE_REPS];
/**
 * Rep 1 is plain Dictation (the message or email the user said they mostly
 * write, else a short message), so the first thing that happens is "I talked
 * and text appeared". Rep 2 is the Prompt rep, and the last rep is the user's
 * own words. Every persona gets exactly one prompt rep.
 */
export function practiceReps(persona: Persona | null): PracticeRep[] {
  const first =
    persona === "email" ? PRACTICE_REPS.email : PRACTICE_REPS.message;
  return [first, PRACTICE_REPS.prompt, PRACTICE_REPS.own];
}

/**
 * Which hotkey a practice rep teaches. Only the prompt rep uses the Prompt key,
 * and only when a text model can answer; every other rep (and the prompt rep
 * with no model) is plain Dictation, which never rewrites.
 */
export type PracticeKey = "dictation" | "prompt";
export function practiceKey(kind: string, canRewrite: boolean): PracticeKey {
  return kind === "prompt" && canRewrite ? "prompt" : "dictation";
}

/**
 * What happens to a practice transcript. The Dictation key never rewrites.
 * - "rewrite": the session came from the Prompt key, or the user clicked
 *   Rewrite, and a text model is connected.
 * - "choose": a prompt rep recorded another way; the rewrite waits for the
 *   user's click (or for the real Prompt key).
 * - "plain": the words land exactly as said.
 */
export function practiceOutcome(input: {
  canRewrite: boolean;
  kind: string;
  entry: string | null;
  asked: boolean;
}): "plain" | "choose" | "rewrite" {
  if (!input.canRewrite) return "plain";
  if (input.entry === "prompt" || input.asked) return "rewrite";
  return input.kind === "prompt" ? "choose" : "plain";
}

export function saveStat(store: Store | null, stat: LessonStat | null) {
  safe(
    () =>
      stat
        ? store?.setItem(STAT_KEY, JSON.stringify(stat))
        : store?.removeItem(STAT_KEY),
    undefined,
  );
}
export function savedStat(store: Store | null): LessonStat | null {
  return safe(() => {
    const raw = store?.getItem(STAT_KEY);
    const v = raw ? (JSON.parse(raw) as LessonStat) : null;
    return v && typeof v.words === "number" && typeof v.fillers === "number"
      ? v
      : null;
  }, null);
}

/** Seconds macOS gets to apply a grant before we offer a relaunch. */
export const RELAUNCH_AFTER_MS = 5000;

/**
 * The Accessibility loop breaker.
 * - "wait": nothing to fix yet (not asked, already trusted, or still within grace).
 * - "relaunch": asked, the user came back from System Settings, and this process
 *   still is not trusted. macOS often applies a fresh grant only to a new process.
 * - "reset": a relaunch already happened and it is still not trusted, so the
 *   Settings entry is stale (usually a rebuilt or re-signed app). Remove it, add again.
 */
export function accessibilityRecovery(input: {
  trusted: boolean;
  attempt: AccessibilityAttempt;
  now: number;
  focused: boolean;
}): "wait" | "relaunch" | "reset" {
  const { trusted, attempt, now, focused } = input;
  if (trusted || attempt.requestedAt === null) return "wait";
  if (attempt.relaunched) return "reset";
  return focused && now - attempt.requestedAt >= RELAUNCH_AFTER_MS
    ? "relaunch"
    : "wait";
}

export type ProviderChoice = "claude" | "chatgpt" | "apikey" | "local";
export interface CliProbe {
  id: string;
  /** The tool's own name, for the hint. */
  name?: string;
  installed: boolean;
  runnable?: boolean;
  signedIn: boolean | null;
  /** What a person types in Terminal to sign in. */
  login?: string;
}
/**
 * "ready": a tool runs and reports a sign-in. "untested": a tool runs and can
 * be chosen, but no sign-in was detected (an API-key or provider install of
 * Claude Code looks like this, as does a tool with no status command).
 * "broken": a tool is installed but did not run or says it is signed out.
 */
export type ChoiceState = "ready" | "untested" | "broken" | "missing" | "setup";

/** Runs, and is not reported signed out (Claude Code only has to run). */
function choosable(cli: CliProbe): boolean {
  return claudeReady(cli) && (cli.id === "claude" || cli.signedIn !== false);
}

/**
 * CLI tiles report what the probe found, over every detected tool: the "Your
 * own CLI" tile stands for all of them. The others open their setup sheet.
 */
export function choiceState(
  choice: ProviderChoice,
  clis: CliProbe[] | null,
): ChoiceState {
  if (choice !== "claude") return "setup";
  const installed = (clis ?? []).filter((cli) => cli.installed);
  if (installed.some((cli) => choosable(cli) && cli.signedIn === true))
    return "ready";
  if (installed.some(choosable)) return "untested";
  return installed.length ? "broken" : "missing";
}

/**
 * The installed tool the hint names, with its own sign-in command: one that
 * runs first, then any installed one. Null when none is installed.
 */
export function cliToFix(
  clis: CliProbe[] | null,
): { name: string; login: string } | null {
  const installed = (clis ?? []).filter((cli) => cli.installed && cli.login);
  const pick = installed.find((cli) => claudeReady(cli)) ?? installed[0];
  return pick?.login ? { name: pick.name ?? pick.id, login: pick.login } : null;
}

/**
 * The installed tool the "your own tool" tile stands for: one that reports a
 * sign-in first, then any that runs and is not signed out. Null when none is.
 */
export function detectedTool(clis: CliProbe[] | null): CliProbe | null {
  const usable = (clis ?? []).filter((cli) => cli.installed && choosable(cli));
  return usable.find((cli) => cli.signedIn === true) ?? usable[0] ?? null;
}

/** A tool's own name, as the user knows it. */
export function toolName(cli: CliProbe): string {
  return cli.name ?? cli.id;
}

/**
 * The one tile marked "Recommended": a rewrite model already on this Mac, else
 * the detected installed tool, else a ChatGPT sign-in.
 */
export function recommendedChoice(input: {
  clis: CliProbe[] | null;
  localReady: boolean;
}): ProviderChoice {
  if (input.localReady) return "local";
  return detectedTool(input.clis) ? "claude" : "chatgpt";
}

/** A download size for a tile: "2.5 GB" from a gigabyte up, else whole MB. */
export function downloadSize(bytes: number): string {
  return bytes >= 1e9
    ? `${(bytes / 1e9).toFixed(1)} GB`
    : `${Math.round(bytes / 1e6)} MB`;
}

const BASE_ORDER: ProviderChoice[] = ["claude", "chatgpt", "apikey", "local"];
/** One-tap options (detected and signed-in CLIs) first, missing CLIs last. */
export function orderedChoices(clis: CliProbe[] | null): ProviderChoice[] {
  const rank = {
    ready: 0,
    untested: 1,
    broken: 2,
    setup: 2,
    missing: 3,
  } as const;
  return [...BASE_ORDER].sort(
    (a, b) => rank[choiceState(a, clis)] - rank[choiceState(b, clis)],
  );
}

const FILLERS = new Set([
  "um",
  "umm",
  "uh",
  "uhm",
  "erm",
  "hmm",
  "like",
  "basically",
  "literally",
  "okay",
  "so",
  "kinda",
  "whatever",
]);
/** Spoken filler words that the rewrite drops ("um,", "Uh" and "like" included). */
export function isFiller(word: string): boolean {
  return FILLERS.has(word.toLowerCase().replace(/[^a-z]/g, ""));
}

/** The reward line after the first rewrite: fillers dropped and how much shorter. */
export function rewardStats(said: string, wrote: string) {
  const words = said.split(/\s+/).filter(Boolean);
  const fillers = words.filter(isFiller).length;
  const before = said.trim().length;
  const after = wrote.trim().length;
  const shorter =
    before > 0 && after > 0 && after < before
      ? Math.round((100 * (before - after)) / before)
      : 0;
  return { fillers, shorter };
}

/** A rewrite as display lines; numbered or bulleted lines become list items. */
export function rewriteLines(text: string) {
  return text
    .split(/\n+/)
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const item = /^(\d+[.)]|[-•*])\s+/.exec(line);
      return item
        ? {
            kind: "item" as const,
            marker: item[1],
            text: line.slice(item[0].length),
          }
        : { kind: "line" as const, marker: "", text: line };
    });
}
