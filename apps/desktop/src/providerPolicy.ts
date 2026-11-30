// Pure rules about which rewriters a user may choose. No React or Tauri imports,
// so node:test can load it.

/**
 * The one user-visible title of the Claude route, identical to `Provider::label`
 * in src-tauri/src/local_cli.rs (a test keeps them equal). Anthropic allows
 * saying in plain text that a product runs Claude Code, not using the name as
 * part of a feature name, so the title is generic and the description names the
 * tool: "Runs the Claude Code you installed".
 */
export const CLAUDE_LABEL = "Your own CLI";
export const CLAUDE_DESCRIPTION = "Runs the Claude Code you installed";

/**
 * https://code.claude.com/docs/en/legal-and-compliance says: "Unless we've
 * mutually agreed otherwise, preinstalling or running Claude Code in your
 * products or services ... requires agreeing to our Commercial Terms of
 * Service". That obligation falls on whoever distributes a build, so the note
 * states the rule.
 */
export const CLAUDE_TERMS_URL =
  "https://code.claude.com/docs/en/legal-and-compliance";
export const CLAUDE_TERMS_NOTE =
  "Anthropic says a product that runs Claude Code requires its maker to agree to Anthropic\u2019s Commercial Terms.";

/** The other installed CLIs, each with its own hotkey permission (local_cli.rs ids and names). */
const CLI_AUTO_SEND_ROWS: [string, string][] = [
  ["codex", "Codex"],
  ["grok", "Grok"],
  ["antigravity", "Antigravity"],
  ["gemini", "Gemini CLI"],
  ["cursor", "Cursor CLI"],
  ["opencode", "OpenCode"],
  ["copilot", "GitHub Copilot CLI"],
  ["qwen", "Qwen Code"],
  ["kimi", "Kimi Code"],
];

/** The settings rows for hotkey auto-send. */
export function autoSendOptions(): [string, string][] {
  return [
    ["claude_code", CLAUDE_LABEL],
    ...CLI_AUTO_SEND_ROWS.map(([id, name]): [string, string] => [
      id,
      `${CLAUDE_LABEL}: ${name}`,
    ]),
    ["chatgpt", "ChatGPT"],
    ["openai", "OpenAI API key"],
    ["anthropic", "Anthropic API key"],
    ["openrouter", "OpenRouter"],
  ];
}

export type RestorePlan = { action: "none" } | { action: "select"; id: string };

/**
 * What to do with the saved default at launch: select it if it is ready, else
 * leave it alone for later.
 */
export function planRestore(
  saved: string | null,
  ready: Record<string, boolean>,
): RestorePlan {
  return saved && ready[saved]
    ? { action: "select", id: saved }
    : { action: "none" };
}

/**
 * The Claude route is ready when the install runs, whatever its sign-in.
 * For every installed tool see `cliReady` in cliProviders.ts.
 */
export function claudeReady(
  status: { installed: boolean; runnable?: boolean } | undefined,
): boolean {
  return !!status?.installed && status.runnable !== false;
}
