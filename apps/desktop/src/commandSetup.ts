// What Command still needs before it can read the screen and rewrite, read only
// from state the frontend already holds. Pure, so node:test can load it.
// Rust still owns every gate; this only names the next thing the user can do.
import { friendlyApiModel } from "./modelLabel";

/** Native reading of the selected rewriter (SetupPermissions.context). */
interface CommandContext {
  rewriter: string | null;
  /** Where it runs, as the Providers page names it. */
  provider?: string | null;
  text_sharing: "local" | "granted" | "ask" | "provider" | null;
  images: boolean;
  /** From the provider's own model metadata; "unknown" counts as text-only. */
  vision?: "yes" | "no" | "unknown" | null;
  image_sharing: boolean;
}

interface CommandSetupInput {
  /** Preferences.contextual_capture_enabled: "Let Command read the screen". */
  captureOn: boolean;
  source: "readable_text" | "screenshot";
  context: CommandContext | undefined;
  accessibility: boolean;
  screenRecording: boolean;
}

export interface CommandSetup {
  ready: boolean;
  /** Plain next steps, in the order to do them. Empty when ready. */
  todo: string[];
}

export function commandSetup(input: CommandSetupInput): CommandSetup {
  const todo: string[] = [];
  const { context } = input;
  if (!context?.rewriter) todo.push("Connect a text model");
  if (!input.captureOn) todo.push("Turn on “Let Command read the screen”");
  const sharing = context?.text_sharing ?? null;
  if (context?.rewriter && sharing !== "local" && sharing !== "granted")
    todo.push(
      sharing === "ask"
        ? `Allow sharing screen text with ${describeRewriter(context)}`
        : "Allow screen text for this provider in Providers",
    );
  if (input.source === "readable_text" && !input.accessibility)
    todo.push("Allow Accessibility");
  if (input.source === "screenshot" && !input.screenRecording)
    todo.push("Allow Screen Recording");
  return { ready: todo.length === 0, todo };
}

const BRANDS: Record<string, string> = {
  claude: "Claude",
  chatgpt: "ChatGPT",
  openai: "OpenAI",
  openrouter: "OpenRouter",
  anthropic: "Anthropic",
};

/** The native rewriter name with its provider's own capitalisation. */
export function displayRewriter(name: string | null | undefined): string {
  if (!name) return "your text model";
  const brand = BRANDS[name.toLowerCase()];
  if (brand) return brand;
  if (/^gpt/i.test(name)) return `GPT${name.slice(3)}`;
  return /^[a-z]+$/.test(name) ? name[0].toUpperCase() + name.slice(1) : name;
}

/**
 * The selected rewriter as the Providers page would name it: the provider, then the
 * model. "OpenAI API (GPT-6 luna)", "ChatGPT sign-in (gpt-6-luna)". Never a fixed brand.
 */
export function describeRewriter(context: CommandContext | undefined): string {
  if (!context?.rewriter) return "your text model";
  const model = /^[a-z0-9]+(?:[-/.][a-z0-9.]+)+$/i.test(context.rewriter)
    ? friendlyApiModel(context.rewriter)
    : displayRewriter(context.rewriter);
  return context.provider ? `${context.provider} (${model})` : model;
}

/** Every provider that can read a screenshot, and what decides which of its models can. */
export const VISION_PROVIDERS: { label: string; models: string }[] = [
  { label: "OpenAI API", models: "GPT-6 luna" },
  { label: "OpenRouter", models: "GPT-6 luna through OpenRouter" },
  {
    label: "Anthropic API",
    models:
      "Claude Sonnet 5.5, and any model your account lists with image input",
  },
  {
    label: "ChatGPT sign-in",
    models: "models whose catalog entry lists image input",
  },
];

type VisionState = "none" | "yes" | "no" | "unknown";

/** Whether the selected model reads images, in plain words, and what Command does about it. */
export function visionSummary(context: CommandContext | undefined): {
  state: VisionState;
  text: string;
} {
  if (!context?.rewriter)
    return { state: "none", text: "Connect a text model in Providers first" };
  const who = describeRewriter(context);
  const vision = context.vision ?? (context.images ? "yes" : "unknown");
  if (vision === "yes")
    return {
      state: "yes",
      text: `${who} reads images, so Command also attaches a screenshot of the window you’re in`,
    };
  return {
    state: vision === "no" ? "no" : "unknown",
    text:
      vision === "no"
        ? `${who} is text-only. Command works from text, and stops when there is none`
        : `${who} hasn’t said whether it reads images, so it counts as text-only. Command works from text, and stops when there is none`,
  };
}

/** The section header word: "On" only when nothing is left to do. */
export function commandSetupLabel(setup: CommandSetup): "On" | "Needs setup" {
  return setup.ready ? "On" : "Needs setup";
}
