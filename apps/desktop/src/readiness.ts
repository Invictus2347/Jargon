// What the General headline may claim. Pure: App feeds it the native snapshots
// (permission status, speech state, shell registration) and renders the answer.
// "Ready when you are." is only returned when every one of them is actually OK;
// a snapshot that has not loaded yet is "checking", never "ready".
// Keep syntax erasable: node --test imports this.

interface ReadinessInput {
  /** `setup_permission_status`, or null before the first reply. */
  permissions: {
    microphone: "granted" | "denied" | "not_requested" | "unavailable";
    accessibility: boolean;
  } | null;
  /** Whether a speech model is selected and installed; null before it loads. */
  speechModelReady: boolean | null;
  /** `shell_status`, or null before the first reply. */
  shell: { shortcut_registered: boolean; shortcut_error: string | null } | null;
  /** Prompt / Command shortcuts the user set that macOS did not register.
   *  Dictation still works, so these never block; they only stop "ready". */
  inactiveModes?: ("prompt" | "command")[];
}

type ReadinessIssue = "microphone" | "model" | "accessibility" | "shortcut";

interface Readiness {
  state: "checking" | "ready" | "partly" | "blocked";
  headline: string;
  /** One line under the headline saying what to do. */
  detail: string | null;
  /** Everything that is wrong, most important first. */
  issues: ReadinessIssue[];
  /** Where the fix lives. */
  fixPage: "Setup health" | "Models" | "General" | null;
  fixLabel: string | null;
}

const MESSAGES: Record<
  ReadinessIssue,
  {
    headline: string;
    detail: string;
    page: "Setup health" | "Models" | "General";
    label: string;
  }
> = {
  microphone: {
    headline: "Jargon can’t hear you yet",
    detail: "Microphone access is off, so there is nothing to dictate with.",
    page: "Setup health",
    label: "Fix microphone",
  },
  model: {
    headline: "Jargon needs a speech model",
    detail:
      "Choose one to download so your voice can be turned into text on this Mac.",
    page: "Models",
    label: "Choose a model",
  },
  accessibility: {
    headline: "Jargon can’t type into your apps yet",
    detail: "Accessibility is off, so dictations are only copied, not typed.",
    page: "Setup health",
    label: "Open Setup health",
  },
  shortcut: {
    headline: "Your Dictation shortcut isn’t active",
    detail:
      "macOS did not accept the shortcut. Choose another one under Shortcuts.",
    // The recorder lives on General, below this headline; Setup health has none.
    page: "General",
    label: "Choose a shortcut",
  },
};

export function readiness(input: ReadinessInput): Readiness {
  const { permissions, speechModelReady, shell } = input;
  const inactiveModes = input.inactiveModes ?? [];
  // A shortcut that is neither registered nor failed is still being installed.
  const shortcutPending =
    !!shell && !shell.shortcut_registered && !shell.shortcut_error;
  if (!permissions || speechModelReady === null || !shell || shortcutPending) {
    return {
      state: "checking",
      headline: "Checking your setup…",
      detail: null,
      issues: [],
      fixPage: null,
      fixLabel: null,
    };
  }
  const issues: ReadinessIssue[] = [];
  if (permissions.microphone !== "granted") issues.push("microphone");
  if (!speechModelReady) issues.push("model");
  if (!permissions.accessibility) issues.push("accessibility");
  if (!shell.shortcut_registered) issues.push("shortcut");
  if (issues.length === 0 && inactiveModes.length > 0) {
    const names = inactiveModes.map((m) =>
      m === "prompt" ? "Prompt" : "Command",
    );
    return {
      state: "partly",
      headline: "Dictation is ready",
      detail: `${names.join(" and ")} ${names.length === 1 ? "shortcut isn’t" : "shortcuts aren’t"} active. Choose another under Shortcuts.`,
      issues,
      fixPage: "General",
      fixLabel: "Choose a shortcut",
    };
  }
  if (issues.length === 0) {
    return {
      state: "ready",
      headline: "Ready when you are.",
      detail: null,
      issues,
      fixPage: null,
      fixLabel: null,
    };
  }
  const first = MESSAGES[issues[0]];
  return {
    state: "blocked",
    headline: first.headline,
    detail:
      issues.length > 1
        ? `${first.detail} ${issues.length - 1} more ${issues.length === 2 ? "thing needs" : "things need"} attention.`
        : first.detail,
    issues,
    fixPage: first.page,
    fixLabel: first.label,
  };
}

/** Every hotkey failure the native shell reported, once each: a refused
 *  registration repeats the same text in all three error fields. */
export function shortcutProblems(
  shell: {
    shortcut_error: string | null;
    mode_shortcut_error: string | null;
    contextual_shortcut_error: string | null;
  } | null,
): string[] {
  return [
    ...new Set(
      [
        shell?.shortcut_error,
        shell?.mode_shortcut_error,
        shell?.contextual_shortcut_error,
      ].filter((message): message is string => !!message),
    ),
  ];
}

/**
 * The General h1. Readiness answers "can I dictate"; a failed or cancelled
 * recording is newer news and must not be contradicted by "Ready when you are."
 */
export function generalHeadline(
  readyState: Readiness,
  phase: string | null | undefined,
  hasError: boolean,
): string {
  if (phase === "failed") return "That recording didn’t work";
  if (hasError) return "That didn’t work";
  if (phase === "recording") return "Listening";
  if (phase === "transcribing") return "Transcribing";
  if (phase === "ready" && readyState.state !== "blocked")
    return "Your words are ready";
  return readyState.headline;
}
