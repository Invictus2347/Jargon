// Pure rules for the "Your own CLI" page: what each detected command-line tool
// reports, how that reads to a person, and when to ask again. No React or
// Tauri imports, so node:test can load it. The native side
// (src-tauri/src/local_cli.rs) owns the facts; this file only words them.

/** One row of `local_cli_ipc` action `status` (serialized `CliStatus`). */
export interface CliStatus {
  id: string;
  name: string;
  installed: boolean;
  runnable?: boolean;
  path: string | null;
  version: string | null;
  /** null: the tool has no way to say without a model call. */
  signedIn: boolean | null;
  /** What a person types in Terminal to sign in. */
  login: string;
  supportsModel: boolean;
  model: string | null;
  warm?: boolean;
  /** Measured above SLOW_CLI_MS for a one-word reply. */
  slow?: boolean;
  /** What stops it acting on the Mac: "disabled", "read-only" or "not enforced". */
  tools?: string;
  /** It runs with the option that saves no transcript of the request. */
  noTranscript?: boolean;
}

/** Above this a hotkey feels slow. Keep equal to `SLOW_MILLIS` in local_cli.rs. */
export const SLOW_CLI_MS = 5000;
export const SLOW_CLI_NOTE = "slow for hotkeys";

/**
 * A tool can be chosen when it runs. Claude Code needs nothing more: its
 * sign-in method (plan, API key or a provider) is the user's and is not ours to
 * restrict. For the others, a tool that says it is signed out cannot be chosen;
 * one that cannot say is allowed and reports a real problem on its first run.
 */
export function cliReady(status: CliStatus | undefined): boolean {
  if (!status?.installed || status.runnable === false) return false;
  return status.id === "claude" || status.signedIn !== false;
}

export function anyCliReady(statuses: CliStatus[] | null | undefined): boolean {
  return !!statuses?.some(cliReady);
}

export type CliState =
  | "checking"
  | "missing"
  | "broken"
  | "signed_out"
  | "logged_in"
  | "unchecked";

export function cliState(status: CliStatus | undefined): CliState {
  if (!status) return "checking";
  if (!status.installed) return "missing";
  if (status.runnable === false) return "broken";
  if (status.signedIn === true) return "logged_in";
  if (status.signedIn === false && status.id !== "claude") return "signed_out";
  return "unchecked";
}

/** The pill: installed, logged in, or not found. */
export function cliPill(status: CliStatus | undefined): string {
  switch (cliState(status)) {
    case "checking":
      return "Checking…";
    case "missing":
      return "Not found";
    case "broken":
      return "Installed, did not run";
    case "signed_out":
      return "Installed · signed out";
    case "logged_in":
      return "Installed · logged in";
    case "unchecked":
      // Claude Code reports "not logged in" for an API-key setup that works, and
      // some tools have no status command: Test connection shows the truth.
      return "Installed · not tested yet";
  }
}

/** What to do next, shown under the pill. Empty when nothing is needed. */
export function cliNote(status: CliStatus | undefined): string {
  if (!status) return "";
  switch (cliState(status)) {
    case "missing":
      return `Install ${status.name} yourself, then run \`${status.login}\` once to sign in.`;
    case "broken":
      return `${status.name} is installed but did not run. Open it once in Terminal.`;
    case "signed_out":
      return `Run \`${status.login}\` in Terminal to sign in.`;
    default:
      return "";
  }
}

/**
 * What the tool may do with a request, per its documented options: whether it
 * can act on the Mac, and whether it keeps a transcript on disk.
 */
export function cliSafety(status: CliStatus | undefined): string {
  if (!status?.tools) return "";
  const tools =
    status.tools === "disabled"
      ? "Tools turned off"
      : status.tools === "read-only"
        ? "Read-only mode"
        : "Tools only asked not to run";
  const transcript = status.noTranscript
    ? "keeps no transcript"
    : "may keep a transcript of each request on disk";
  return `${tools} · ${transcript}`;
}

/** Installed tools first, then missing ones, each group in the native order. */
export function orderCliStatuses(statuses: CliStatus[]): CliStatus[] {
  return [...statuses].sort(
    (a, b) => Number(b.installed) - Number(a.installed),
  );
}

/** The slow-for-hotkeys note for a measured latency, or "". */
export function latencyNote(millis: number): string {
  return millis > SLOW_CLI_MS ? ` (${SLOW_CLI_NOTE})` : "";
}

/** The window events `onReturn` listens to; injectable for tests. */
export interface ReturnTarget {
  win: Pick<Window, "addEventListener" | "removeEventListener">;
  doc: Pick<
    Document,
    "visibilityState" | "addEventListener" | "removeEventListener"
  >;
}

/**
 * Calls `handler` whenever the person comes back to the window: it gains focus
 * or the page becomes visible. The CLI panes refresh on this, not on a timer:
 * a tool is installed or signed in from Terminal, so that is when it changes.
 * Returns the cancel function.
 */
export function onReturn(
  handler: () => void,
  target: ReturnTarget = { win: window, doc: document },
): () => void {
  const { win, doc } = target;
  const onVisibility = () => {
    if (doc.visibilityState === "visible") handler();
  };
  win.addEventListener("focus", handler);
  doc.addEventListener("visibilitychange", onVisibility);
  return () => {
    win.removeEventListener("focus", handler);
    doc.removeEventListener("visibilitychange", onVisibility);
  };
}
