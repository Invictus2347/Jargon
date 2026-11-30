// Pure rules for the Settings model-connection panel: what each provider is,
// which one each hotkey uses, and the one-time permission for hotkeys to send.
// No React or Tauri imports, so node:test can load it.
import { CLAUDE_LABEL } from "./providerPolicy";

export type PanelProviderId =
  | "chatgpt"
  | "anthropic"
  | "openai"
  | "openrouter"
  | "local"
  | "claude";

/** The list's order: the quickest route first, the opt-in CLI last and apart. */
export const PANEL_ORDER: PanelProviderId[] = [
  "chatgpt",
  "anthropic",
  "openai",
  "openrouter",
  "local",
  "claude",
];

export const OWN_CLI_WARNING =
  "Runs a command-line AI tool you installed yourself, signed in however you set it up. Jargon never sees its login. Using a subscription this way may fall outside the vendor’s terms for third-party apps (Anthropic’s, for Claude Code), so it is off the hotkeys until you allow it, and it is slower than the other routes.";

/** Each installed tool has its own saved hotkey permission. */
export const OTHER_CLI_SEND_NOTE =
  "Hotkeys can send straight to the tool you use once you allow it for that tool. Each tool asks once; turn it off here at any time. A tool marked slow for hotkeys takes more than about 5 seconds.";

/**
 * How the first-run and consent copy names the CLI route in plain words. The
 * provider title ("Your own CLI") is a Rust-synced label; this is only what a
 * person would say, and it names no vendor product as a Jargon feature.
 */
export const OWN_TOOL_NAME = "AI tool you installed";
export const OWN_TOOL_INLINE = "your installed AI tool";

export type ProviderKind = "subscription" | "api_key" | "local" | "own_cli";

export interface ProviderBlurb {
  id: PanelProviderId;
  /** The name shown in lists and in "Prompt uses ...". */
  name: string;
  kind: ProviderKind;
  short: string;
  note: string;
}

export const PROVIDER_BLURBS: Record<PanelProviderId, ProviderBlurb> = {
  chatgpt: {
    id: "chatgpt",
    name: "ChatGPT sign-in",
    kind: "subscription",
    short: "Your ChatGPT plan · no key",
    note: "Sign in with your browser. Rewrites use your ChatGPT plan, not an API key, if OpenAI has approved Jargon for plan usage.",
  },
  anthropic: {
    id: "anthropic",
    name: "Anthropic key",
    kind: "api_key",
    short: "Claude · API key, pay per use",
    note: "Anthropic does not let other apps use a Claude Pro or Max login, so Claude connects with an Anthropic API key (billed to your API account) or through OpenRouter.",
  },
  openai: {
    id: "openai",
    name: "OpenAI key",
    kind: "api_key",
    short: "GPT · API key, pay per use",
    note: "Billed to your OpenAI API account.",
  },
  openrouter: {
    id: "openrouter",
    name: "OpenRouter",
    kind: "api_key",
    short: "Claude, GPT and more · browser sign-in or key",
    note: "Sign in with your browser to create a key, or paste one. Billed through OpenRouter. A route to Claude without an Anthropic key.",
  },
  local: {
    id: "local",
    name: "Local model",
    kind: "local",
    short: "Ollama, LM Studio or a download · stays on this Mac",
    note: "Free. Your text never leaves this Mac.",
  },
  claude: {
    id: "claude",
    name: CLAUDE_LABEL,
    kind: "own_cli",
    short: "A command-line AI tool you installed · opt-in",
    note: OWN_CLI_WARNING,
  },
};

export type HotkeyMode = "Dictation" | "Prompt" | "Command";

/** The one phrase for the action that makes a provider the rewriter. */
export const USE_FOR_MODES = "Use for Prompt & Command";

export type AssignPlan = "auto" | "offer";

/**
 * What connecting a cloud provider may do to Prompt and Command. With no model
 * in use, or only the Local model nobody picked, the new provider takes over
 * and the user is told, with an undo. If the user already chose a model
 * (anything saved, or a cloud provider in use), connecting must not move them:
 * it only offers "Use for Prompt & Command".
 */
export function assignPlan(
  active: string | null,
  saved: string | null,
): AssignPlan {
  if (active === null) return "auto";
  if (active === "local") return saved === null ? "auto" : "offer";
  return "offer";
}

/** The one-line notice after a provider took over Prompt and Command. */
export function assignedNotice(name: string): string {
  return `Prompt and Command now use ${name}.`;
}

export interface ModeUse {
  mode: HotkeyMode;
  /** What the hotkey does with a model, in the user's words. */
  uses: string;
  /** True when this hotkey sends text off this Mac. */
  sends: boolean;
  state: "no_model_needed" | "ready" | "needs_provider" | "needs_consent";
}

/** Whether a provider's text leaves this Mac. */
export function sendsOffMac(id: PanelProviderId | null): boolean {
  return id !== null && id !== "local";
}

/**
 * Which model each hotkey uses. Dictation never calls a text model. Prompt and Command
 * use the one connected rewriter; a remote one only runs from the hotkey after
 * the user allows hotkey sending, otherwise it waits for Send in Jargon.
 */
export function modeUses(
  active: PanelProviderId | null,
  consented: boolean,
  cli: { name: string; canAllowHotkeys: boolean } | null = null,
): ModeUse[] {
  const dictate: ModeUse = {
    mode: "Dictation",
    uses: "The speech model on this Mac, no text model. Nothing is sent.",
    sends: false,
    state: "no_model_needed",
  };
  const rewriter = (mode: HotkeyMode): ModeUse => {
    if (!active) {
      return {
        mode,
        uses: "No model connected. Your words are pasted as dictated.",
        sends: false,
        state: "needs_provider",
      };
    }
    const name =
      active === "claude" && cli
        ? `${cli.name} (your own CLI)`
        : PROVIDER_BLURBS[active].name;
    if (!sendsOffMac(active)) {
      return {
        mode,
        uses: `${name} on this Mac`,
        sends: false,
        state: "ready",
      };
    }
    if (active === "claude" && cli && !cli.canAllowHotkeys) {
      return {
        mode,
        uses: `${name}, after you press Send in Jargon`,
        sends: true,
        state: "needs_consent",
      };
    }
    return consented
      ? { mode, uses: `${name}`, sends: true, state: "ready" }
      : {
          mode,
          uses: `${name}, after you allow hotkey sending`,
          sends: true,
          state: "needs_consent",
        };
  };
  return [dictate, rewriter("Prompt"), rewriter("Command")];
}

/** The installed CLIs with their own saved permission (ids as in local_cli.rs). */
export const CLI_AUTO_SEND_IDS = [
  "codex",
  "grok",
  "antigravity",
  "gemini",
  "cursor",
  "opencode",
  "copilot",
  "qwen",
  "kimi",
] as const;
export type CliAutoSendKey = (typeof CLI_AUTO_SEND_IDS)[number];

export type AutoSendKey =
  | "openai"
  | "anthropic"
  | "openrouter"
  | "chatgpt"
  | "claude_code"
  | CliAutoSendKey;

/**
 * The saved permission for one installed CLI, by its id. Null while the tool in use
 * is not known yet (or the id is unknown), so nothing is saved under the wrong tool.
 */
export function cliAutoSendKey(
  cliId: string | null | undefined,
): AutoSendKey | null {
  if (!cliId) return null;
  if (cliId === "claude") return "claude_code";
  return (CLI_AUTO_SEND_IDS as readonly string[]).includes(cliId)
    ? (cliId as CliAutoSendKey)
    : null;
}

/**
 * The saved permission that lets a provider's hotkey rewrites send without Send.
 * For the CLI route it is the active tool's own permission (Claude Code when unknown).
 */
export function autoSendKey(
  id: PanelProviderId | null,
  cliId: string | null = null,
): AutoSendKey | null {
  switch (id) {
    case "openai":
    case "anthropic":
    case "openrouter":
    case "chatgpt":
      return id;
    case "claude":
      return cliAutoSendKey(cliId);
    default:
      return null;
  }
}

export interface HotkeyConsent {
  /** The provider sends text off this Mac, so the permission applies. */
  required: boolean;
  granted: boolean;
  key: AutoSendKey | null;
}

export function hotkeyConsent(
  active: PanelProviderId | null,
  autoSend: Partial<Record<string, boolean>>,
  cliId: string | null = null,
): HotkeyConsent {
  const key = autoSendKey(active, cliId);
  // The CLI route always needs a permission; until its tool is known it reads as not given.
  if (!key && active === "claude")
    return { required: true, granted: false, key: null };
  if (!key) return { required: false, granted: true, key: null };
  return { required: true, granted: autoSend[key] === true, key };
}

export const CONSENT_TITLE = "Let the hotkeys send your text";

/** Who receives the text, in a sentence: the company or service, not the credential. */
export function destinationName(id: PanelProviderId): string {
  switch (id) {
    case "anthropic":
      return "Anthropic";
    case "openai":
      return "OpenAI";
    case "chatgpt":
      return "ChatGPT";
    default:
      return PROVIDER_BLURBS[id].name;
  }
}

/**
 * The one plain rule for what leaves this Mac and when, shown wherever a
 * provider is connected. `name` is the destination, e.g. "Anthropic".
 */
export function sendingRule(name: string): string {
  return `Dictation sends nothing. Prompt and Command send your words to ${name} (Command also the screen text or screenshot you allowed): from the hotkey only after you allow hotkey sending, otherwise after you press Send in Jargon.`;
}

/** The one-line sharing switch note inside a provider's Details. */
export function sharingSwitchNote(name: string): string {
  return `Lets Prompt and Command send your words and writing style to ${name}.`;
}

/** One line for the first-run card: what changes if the user allows or not. */
export function consentSummary(name: string, granted: boolean): string {
  return granted
    ? `On: Prompt and Command send what you say to ${name} the moment you let go. Dictation never sends anything.`
    : `Off: Prompt and Command wait for your Send in Jargon before using ${name}. Allow it to send the moment you let go. Dictation never sends anything.`;
}

/**
 * The one-time permission, in plain words. It says what is sent, when, what
 * happens without it, what happens when the provider fails, and how to undo it.
 */
export function consentCopy(id: PanelProviderId): string[] {
  const name = destinationName(id);
  const lines = [
    `When you release the Prompt or Command hotkey, Jargon sends what you said, and any selected or on-screen text you chose to include, to ${name}. Dictation never sends anything.`,
    "Without this permission those hotkeys do not run by themselves. They stop at “Waiting for your Send” in Jargon, and nothing is pasted until you open Jargon and press Send.",
    id === "chatgpt"
      ? "If ChatGPT fails, hits your plan’s usage limit or does not answer within 25 seconds, Jargon pastes your words as dictated and says why."
      : "If the model fails or is too slow, Jargon pastes your words as dictated and says why.",
    "You can turn this off here at any time.",
  ];
  if (id === "claude") {
    lines.splice(
      2,
      0,
      "This runs the CLI you installed on this Mac, which may fall outside Anthropic’s third-party terms. Allow it only if you accept that.",
    );
  }
  return lines;
}

export interface TestSupport {
  tested: boolean;
  /** What the Test button does, or plainly why there is none. */
  note: string;
}

/** What "Test connection" does for each provider; none is left silently untested. */
export const TEST_SUPPORT: Record<PanelProviderId, TestSupport> = {
  chatgpt: {
    tested: true,
    note: "Sends one tiny request through your ChatGPT sign-in, the way a hotkey does, and shows ChatGPT’s answer or its error.",
  },
  anthropic: {
    tested: true,
    note: "Sends a few tokens with your key and shows Anthropic’s answer or its error.",
  },
  openai: {
    tested: true,
    note: "Sends a few tokens with your key and shows OpenAI’s answer or its error.",
  },
  openrouter: {
    tested: true,
    note: "Sends a few tokens with your key and shows OpenRouter’s answer or its error.",
  },
  local: {
    tested: true,
    note: "Sends one tiny request to your Ollama or LM Studio model and shows how long it took. The first call after the model was unloaded includes loading it.",
  },
  claude: {
    tested: true,
    note: "Runs the tool once with a tiny request and shows its answer, its error and how long it took. It can take several seconds.",
  },
};

export interface ChoosableModel {
  slug: string;
  display_name?: string;
}

const FAST_MODEL = /(^|[-_ ])(mini|nano|luna|spark|fast|flash)([-_ ]|$)/i;

/**
 * The model to pick automatically right after sign-in so a hotkey works at
 * once: a small, fast one when the list has one, else the first listed. It is
 * only a starting point; the user can change it in the model picker.
 */
export function preferredChatgptModel(models: ChoosableModel[]): string | null {
  if (models.length === 0) return null;
  const fast = models.find((model) => FAST_MODEL.test(model.slug));
  return (fast ?? models[0]).slug;
}
