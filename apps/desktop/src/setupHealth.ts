// What Setup health says, row by row, read from the native snapshots Rust
// already publishes (permissions, shell registration, speech state, saved
// preferences). Pure, so node:test can load it. The summary counts every row,
// so "Ready" cannot appear while any row below it needs attention.
// Keep syntax erasable: node --test imports this.
import { friendlyModelName } from "./modelLabel";
import { formatShortcut } from "./shortcut";
import type { CommandSetup } from "./commandSetup";

/** The control a Fix button leads to. App maps each one to the real control. */
export type FixTarget =
  | "microphone"
  | "microphone-device"
  | "speech-model"
  | "dictation-shortcut"
  | "accessibility"
  | "text-model"
  | "prompt-shortcut"
  | "command-shortcut"
  | "command-access"
  | "screen-recording";

type RowStatus = "ready" | "attention" | "off";

export interface HealthRow {
  id: string;
  label: string;
  group: "dictation" | "modes";
  icon:
    | "mic"
    | "models"
    | "keyboard"
    | "accessibility"
    | "providers"
    | "eye"
    | "laptop";
  /** "off" is a state the user has not asked to use; it is not a problem. */
  status: RowStatus;
  /** Dictation cannot work without it. */
  required: boolean;
  detail: string;
  fix?: { label: string; target: FixTarget };
}

interface HealthInput {
  permissions: {
    microphone: "granted" | "denied" | "not_requested" | "unavailable";
    accessibility: boolean;
    screen_recording: boolean;
  } | null;
  speech: {
    status: {
      selectedModelId: string | null;
      models: {
        id: string;
        installed: boolean;
        verified: boolean;
        error?: string | null;
      }[];
    };
    catalog: { id: string; name: string }[];
  } | null;
  shell: {
    shortcut: string;
    shortcut_registered: boolean;
    shortcut_error: string | null;
    prompt_shortcut_registered: boolean;
    mode_shortcut_error: string | null;
    contextual_shortcut_registered: boolean;
    contextual_shortcut_error: string | null;
    jargon_available: boolean;
  } | null;
  preferences: {
    prompt_shortcut: string | null;
    contextual_shortcut: string | null;
    contextual_capture_enabled: boolean;
    contextual_source: "readable_text" | "screenshot";
  } | null;
  /** The same Command readiness the General section reads. */
  command: CommandSetup;
}

export function healthRows(input: HealthInput): HealthRow[] {
  const { permissions, speech, shell, preferences, command } = input;
  const mic = permissions?.microphone;
  const accessibility = !!permissions?.accessibility;
  const selected = speech?.status.selectedModelId ?? null;
  const installed = speech?.status.models.find((m) => m.id === selected);
  const speechGood =
    !!selected && !!installed?.installed && !!installed.verified;
  const screenshots =
    !!preferences?.contextual_capture_enabled &&
    preferences.contextual_source === "screenshot";
  const screenRecording = !!permissions?.screen_recording;
  const shown = (value: string | null | undefined) =>
    value ? formatShortcut(value, "mac") : null;

  const rows: HealthRow[] = [
    {
      id: "microphone",
      label: "Microphone",
      group: "dictation",
      icon: "mic",
      required: true,
      status: mic === "granted" ? "ready" : "attention",
      detail:
        mic === "granted"
          ? "Allowed"
          : mic === "denied"
            ? "Turned off in System Settings"
            : mic === "unavailable"
              ? "No microphone found"
              : "Not allowed yet",
      fix:
        mic === "granted"
          ? undefined
          : mic === "unavailable"
            ? { label: "Choose", target: "microphone-device" }
            : { label: "Fix", target: "microphone" },
    },
    {
      id: "speech-model",
      label: "Speech model",
      group: "dictation",
      icon: "models",
      required: true,
      status: speechGood ? "ready" : "attention",
      detail: installed?.error
        ? "Needs repair"
        : selected && installed?.installed
          ? installed.verified
            ? friendlyModelName(
                speech?.catalog.find((m) => m.id === selected)?.name ??
                  "Installed",
              )
            : "Verifying…"
          : "None installed",
      fix:
        selected && installed?.installed && !installed.error
          ? undefined
          : { label: "Choose", target: "speech-model" },
    },
    {
      id: "dictation-shortcut",
      label: "Dictation shortcut",
      group: "dictation",
      icon: "keyboard",
      required: true,
      status: shell?.shortcut_registered ? "ready" : "attention",
      detail: shell?.shortcut_registered
        ? `Registered · ${shown(shell.shortcut)}`
        : (shell?.shortcut_error ?? "Starting…"),
      fix: shell?.shortcut_registered
        ? undefined
        : { label: "Fix", target: "dictation-shortcut" },
    },
    {
      id: "accessibility",
      label: "Accessibility",
      group: "dictation",
      icon: "accessibility",
      required: true,
      status: accessibility ? "ready" : "attention",
      detail: accessibility
        ? "Allowed. Jargon can type into apps"
        : "Switch Jargon on in Accessibility so it can type for you",
      fix: accessibility
        ? undefined
        : { label: "Open settings", target: "accessibility" },
    },
    {
      id: "text-model",
      label: "Text model",
      group: "modes",
      icon: "providers",
      required: false,
      status: shell?.jargon_available ? "ready" : "attention",
      detail: shell?.jargon_available
        ? "Connected. Prompt and Command can rewrite"
        : "Not connected. Dictation works without one; Prompt and Command need it",
      fix: shell?.jargon_available
        ? undefined
        : { label: "Connect", target: "text-model" },
    },
    {
      id: "prompt-shortcut",
      label: "Prompt shortcut",
      group: "modes",
      icon: "keyboard",
      required: false,
      status: shell?.prompt_shortcut_registered ? "ready" : "attention",
      detail: shell?.prompt_shortcut_registered
        ? `Registered · ${shown(preferences?.prompt_shortcut) ?? "set"}`
        : !preferences?.prompt_shortcut
          ? "Not set. Choose a shortcut to use Prompt"
          : (shell?.mode_shortcut_error ??
            "Not active. Choose another shortcut"),
      fix: shell?.prompt_shortcut_registered
        ? undefined
        : {
            label: preferences?.prompt_shortcut ? "Fix" : "Set",
            target: "prompt-shortcut",
          },
    },
    {
      id: "command-shortcut",
      label: "Command shortcut",
      group: "modes",
      icon: "keyboard",
      required: false,
      status: shell?.contextual_shortcut_registered ? "ready" : "attention",
      detail: shell?.contextual_shortcut_registered
        ? `Registered · ${shown(preferences?.contextual_shortcut) ?? "set"}`
        : !preferences?.contextual_shortcut
          ? "Not set. Choose a shortcut to use Command"
          : (shell?.contextual_shortcut_error ??
            "Not active. Choose another shortcut"),
      fix: shell?.contextual_shortcut_registered
        ? undefined
        : {
            label: preferences?.contextual_shortcut ? "Fix" : "Set",
            target: "command-shortcut",
          },
    },
    {
      id: "command-access",
      label: "Command screen access",
      group: "modes",
      icon: "eye",
      required: false,
      status: command.ready ? "ready" : "attention",
      detail: command.ready
        ? "On. Command reads the screen only when you press its key"
        : `${command.todo.join(", then ")}`,
      fix: command.ready
        ? undefined
        : { label: "Set up", target: "command-access" },
    },
    {
      id: "screen-recording",
      label: "Screen Recording",
      group: "modes",
      icon: "laptop",
      required: false,
      // Only Command screenshots need it; with text reading it is not a problem.
      status: screenRecording ? "ready" : screenshots ? "attention" : "off",
      detail: screenRecording
        ? "Allowed. Jargon can take a Command screenshot"
        : screenshots
          ? "Needed for Command screenshots. Not allowed yet"
          : "Off. Only needed if Command reads the screen as an image",
      fix: screenRecording
        ? undefined
        : { label: "Allow", target: "screen-recording" },
    },
  ];
  return rows;
}

interface HealthSummary {
  state: "ready" | "partly" | "blocked";
  /** Rows that need attention, required or not. */
  attention: number;
  requiredAttention: number;
  headline: string;
  detail: string;
}

const count = (n: number) => (n === 1 ? "One thing" : `${n} things`);

/** The headline reads every row: Ready only when no row needs attention. */
export function healthSummary(rows: HealthRow[]): HealthSummary {
  const attention = rows.filter((r) => r.status === "attention").length;
  const requiredAttention = rows.filter(
    (r) => r.status === "attention" && r.required,
  ).length;
  if (requiredAttention > 0)
    return {
      state: "blocked",
      attention,
      requiredAttention,
      // Only the required rows stop dictation; the rest is said after them.
      headline: `${count(requiredAttention)} ${requiredAttention === 1 ? "needs" : "need"} attention`,
      detail:
        `Fix ${requiredAttention === 1 ? "it" : "them"} to dictate.` +
        (attention > requiredAttention
          ? ` ${count(attention - requiredAttention)} more for Prompt and Command.`
          : ""),
    };
  if (attention > 0)
    return {
      state: "partly",
      attention,
      requiredAttention,
      headline: "Dictation is ready",
      // Said as a caution under a check mark: dictation works, the rest is extra.
      detail: `${count(attention)} left for Prompt and Command`,
    };
  return {
    state: "ready",
    attention,
    requiredAttention,
    headline: "Ready",
    detail: "Dictation, Prompt and Command are all set.",
  };
}
