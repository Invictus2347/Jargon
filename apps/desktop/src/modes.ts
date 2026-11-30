// The three ways to talk to Jargon, named once. Every screen that introduces a
// mode (first run, Settings > Shortcuts) reads its name, default key and
// one-line promise from here so the words and hotkeys cannot drift.
// Keep syntax erasable: node --test imports this.
//
// Truth lives in Rust: crates/jargon-vault/src/preferences.rs holds the default
// accelerators (DEFAULT_DICTATION_SHORTCUT, DEFAULT_PROMPT_SHORTCUT,
// DEFAULT_CONTEXTUAL_SHORTCUT) and src-tauri/src/pill.rs the bar colours.

type ModeId = "dictation" | "prompt" | "command";

export interface ModeInfo {
  id: ModeId;
  /** The one user-facing name. */
  name: string;
  /** One line: what happens to your words. */
  blurb: string;
  /** The same promise in a few words, for Settings rows (the rest sits behind More). */
  short: string;
  /** Shipped default accelerator, in the stored Tauri form. */
  defaultShortcut: string;
  /** The recording pill's bar colour for this mode. */
  pill: string;
}

export const MODES: readonly ModeInfo[] = [
  {
    id: "dictation",
    name: "Dictation",
    blurb: "Speak, and Jargon pastes exactly what you said.",
    short: "Speak, and Jargon pastes exactly what you said.",
    defaultShortcut: "Control+Shift+Space",
    pill: "white",
  },
  {
    id: "prompt",
    name: "Prompt",
    blurb:
      "Speak a rough request. A text model rewrites it into a clean prompt, then Jargon pastes it.",
    short: "Turns a rough spoken request into a clean prompt.",
    defaultShortcut: "Control+Shift+P",
    pill: "blue",
  },
  {
    id: "command",
    name: "Command",
    blurb:
      "Uses what is on your screen or selected as context. The text model acts on it, then Jargon pastes the result.",
    short: "Acts on your screen or selection, then pastes the result.",
    defaultShortcut: "Control+Shift+C",
    pill: "orange",
  },
];

/**
 * Auto Prompt: Prompt mode for text you already have. Not a hotkey mode; it is
 * the macOS Services item registered in src-tauri/Info.plist, whose title must
 * match `SERVICE_MENU_TITLE` in src-tauri/src/auto_prompt.rs.
 */
export const AUTO_PROMPT = {
  name: "Auto Prompt",
  menuTitle: "Auto Prompt with Jargon",
  copyMenuTitle: "Auto Prompt with Jargon (Copy)",
  howTo:
    "Select text in any app, right-click, and choose Services > Auto Prompt with Jargon.",
  blurb:
    "Your Prompt role and text model rewrite it into a prompt that replaces the selection. If the provider waits for your Send in Jargon or takes longer than about 25 seconds, the prompt is ready to copy in Jargon instead. On text you cannot edit, such as a web page or PDF, choose Auto Prompt with Jargon (Copy). If it fails, your text stays as it was.",
  maxChars: 8000,
} as const;

/** What the bars do after a paste, shown beside the mode list. */
export const PILL_RESULT_NOTE =
  "The bars turn green once your text is pasted. If Jargon can only copy it, the pill says so.";

/** The requirement that is easy to miss, one line per mode. */
export const MODE_NEEDS: Record<ModeId, string | null> = {
  dictation: null,
  prompt: "Needs a text model.",
  command: "Needs a text model and your permission to read the screen.",
};

/**
 * Where that permission is turned on, said for where the reader is: first run
 * has no settings page yet, and Settings already has the button right below.
 */
export const COMMAND_SCREEN_HINT: Record<"firstrun" | "settings", string> = {
  firstrun: "You can set that up on the last step, or later in Settings.",
  settings: "Use the button below to turn it on.",
};

export type ModeShortcuts = Record<ModeId, string | null | undefined>;

/** Pick the three saved accelerators out of the settings and shell snapshots. */
export function modeShortcuts(
  preferences: {
    dictation_shortcut?: string | null;
    prompt_shortcut?: string | null;
    contextual_shortcut?: string | null;
  } | null,
  shellDictation?: string | null,
): ModeShortcuts {
  return {
    dictation: shellDictation ?? preferences?.dictation_shortcut ?? null,
    prompt: preferences?.prompt_shortcut ?? null,
    command: preferences?.contextual_shortcut ?? null,
  };
}

/** "Hold" or "Press" for the leading verb of a how-to line. */
export function holdVerb(behavior: "hold" | "toggle" | null | undefined) {
  return behavior === "toggle" ? "Press" : "Hold";
}
