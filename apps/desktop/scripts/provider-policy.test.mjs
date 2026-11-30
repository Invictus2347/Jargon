import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const policy = loadTs("providerPolicy.ts");
const plan = loadTs("chatgptPlanUi.ts");

function memory(initial = {}) {
  const map = new Map(Object.entries(initial));
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
  };
}

test("a saved default is selected at launch when ready, and kept for later when not", () => {
  const ready = { claude: true, local: false };
  assert.equal(policy.planRestore(null, ready).action, "none");
  const claude = policy.planRestore("claude", ready);
  assert.equal(claude.action, "select");
  assert.equal(claude.id, "claude");
  assert.equal(
    policy.planRestore("local", ready).action,
    "none",
    "a default that is just not ready yet is kept for later",
  );
});

const rust = readFileSync(
  fileURLToPath(new URL("../src-tauri/src/local_cli.rs", import.meta.url)),
  "utf8",
);

test("the Claude route has one title, generic, identical in TypeScript and Rust", () => {
  // Every CLI, Codex included, shares the title.
  const rustTitle = /pub fn label\(self\)[^{]*\{\s*"([^"]+)"\s*\}/.exec(rust);
  assert.ok(rustTitle, "Rust label() found");
  assert.equal(policy.CLAUDE_LABEL, rustTitle[1]);
  // Anthropic: no Claude Code or Anthropic name "as part of your own product, feature".
  assert.doesNotMatch(policy.CLAUDE_LABEL, /claude|anthropic/i);
  // The descriptive reference to the tool lives in the description.
  assert.equal(policy.CLAUDE_DESCRIPTION, "Runs the Claude Code you installed");
});

test("the auto-send list has a row for every CLI, Codex included, and every other route", () => {
  const ids = Array.from(policy.autoSendOptions(), ([id]) => id);
  assert.deepEqual(ids, [
    "claude_code",
    "codex",
    "grok",
    "antigravity",
    "gemini",
    "cursor",
    "opencode",
    "copilot",
    "qwen",
    "kimi",
    "chatgpt",
    "openai",
    "anthropic",
    "openrouter",
  ]);
  const labels = Array.from(policy.autoSendOptions(), ([, label]) => label);
  assert.ok(labels.every((label) => !/claude code/i.test(label)));
  assert.ok(labels.includes(`${policy.CLAUDE_LABEL}: Codex`));
});

test("Claude is ready when it runs, whatever its sign-in method", () => {
  assert.equal(policy.claudeReady({ installed: true, runnable: true }), true);
  assert.equal(policy.claudeReady({ installed: true }), true);
  assert.equal(policy.claudeReady({ installed: true, runnable: false }), false);
  assert.equal(
    policy.claudeReady({ installed: false, runnable: false }),
    false,
  );
  assert.equal(policy.claudeReady(undefined), false);
});

test("the Claude terms note states the rule, links the page, and neither instructs the user nor claims it is met", () => {
  assert.equal(
    policy.CLAUDE_TERMS_URL,
    "https://code.claude.com/docs/en/legal-and-compliance",
  );
  assert.match(policy.CLAUDE_TERMS_NOTE, /Commercial Terms/);
  assert.doesNotMatch(policy.CLAUDE_TERMS_NOTE, /Jargon/);
  assert.doesNotMatch(policy.CLAUDE_TERMS_NOTE, /\byou\b|\byour\b/i);
});

test("every sentence that mentions a ChatGPT plan is conditional on OpenAI's approval", () => {
  assert.match(plan.OFFER_BODY, /If OpenAI has approved/);
  assert.match(plan.APPROVAL_NOTE, /not confirmed/);
});

test("a ChatGPT usage limit shows Manage usage as the action, and only on the ChatGPT route", () => {
  const notice = plan.usageLimitNotice("chatgpt", "rate_limited");
  assert.equal(notice.title, "Usage limit reached");
  assert.equal(notice.actionLabel, "Manage usage");
  assert.equal(notice.url, "https://chatgpt.com/settings/usage");
  assert.equal(plan.usageLimitNotice("openai", "rate_limited"), null);
  assert.equal(plan.usageLimitNotice("chatgpt", "provider_unavailable"), null);
  assert.equal(plan.usageLimitNotice("chatgpt", undefined), null);
  assert.equal(plan.usageLimitNotice(null, "rate_limited"), null);
});

test("the native side reports a usage limit as rate_limited, and a test pins the documented codes", () => {
  const inference = readFileSync(
    fileURLToPath(
      new URL("../src-tauri/src/chatgpt/inference.rs", import.meta.url),
    ),
    "utf8",
  );
  assert.match(inference, /subscription_sharing_usage_limit_exceeded/);
  assert.match(inference, /subscription_sharing_usage_unavailable/);
  // Both the HTTP reply and the stream event report the plan limit as rate limited.
  assert.match(
    inference,
    /RewriteFailure::new\(USAGE_LIMIT, ErrorCode::RateLimited, true\)/,
  );
  assert.match(
    inference,
    /RewriteFailure::in_stream\(\s*ErrorCode::RateLimited,\s*USAGE_LIMIT/,
  );
});

test("ChatGPT plan wording matches OpenAI's UI guidelines", () => {
  assert.equal(plan.SIGN_IN_LABEL, "Continue with ChatGPT");
  assert.equal(plan.INDICATOR_TEXT, "Using ChatGPT plan");
  assert.equal(plan.MANAGE_USAGE_LABEL, "Manage usage");
  assert.equal(plan.MANAGE_USAGE_URL, "https://chatgpt.com/settings/usage");
  assert.equal(plan.NOTICE_TITLE, "You’re using your ChatGPT plan");
  assert.equal(plan.NOTICE_ACTION, "Got it");
});

test("the indicator shows only while requests use the plan", () => {
  const base = { phase: "connected", planUsage: true, selected: true };
  assert.equal(plan.showIndicator(base), true);
  assert.equal(plan.showIndicator({ ...base, selected: false }), false);
  assert.equal(plan.showIndicator({ ...base, planUsage: false }), false);
  assert.equal(plan.showIndicator({ ...base, phase: "signing_in" }), false);
  assert.equal(plan.showIndicator(null), false);
});

test("the first-sign-in modal shows once and only after plan usage is granted", () => {
  const granted = { phase: "connected", planUsage: true, selected: false };
  assert.equal(plan.showFirstSignInNotice(granted, false), true);
  assert.equal(plan.showFirstSignInNotice(granted, true), false);
  assert.equal(
    plan.showFirstSignInNotice({ ...granted, planUsage: false }, false),
    false,
    "no claim of plan use when OpenAI did not grant it",
  );
  assert.equal(
    plan.showFirstSignInNotice({ ...granted, phase: "signing_in" }, false),
    false,
  );
  const store = memory();
  assert.equal(plan.noticeSeen(store), false);
  plan.markNoticeSeen(store);
  assert.equal(plan.noticeSeen(store), true, "dismissed stays dismissed");
  assert.equal(plan.noticeSeen(null), false);
});

test("an ended sign-in shows one 'Sign in again' state and never the plan indicator", () => {
  const ended = {
    phase: "connected",
    planUsage: true,
    selected: true,
    needsReauth: true,
  };
  assert.equal(plan.needsSignInAgain(ended), true);
  assert.equal(plan.needsSignInAgain({ ...ended, needsReauth: false }), false);
  assert.equal(
    plan.needsSignInAgain({ ...ended, phase: "disconnected" }),
    false,
    "a signed-out account has nothing to sign in again to",
  );
  assert.equal(
    plan.needsSignInAgain({
      phase: "connected",
      planUsage: true,
      selected: true,
    }),
    false,
    "older hosts",
  );
  assert.equal(plan.needsSignInAgain(null), false);
  assert.equal(
    plan.showIndicator(ended),
    false,
    "not 'Using ChatGPT plan' while it cannot",
  );
  assert.equal(
    plan.showFirstSignInNotice({ ...ended, selected: false }, false),
    false,
  );
  assert.equal(plan.REAUTH_LABEL, "Sign in again");
  assert.match(plan.REAUTH_BODY, /revoked or has expired/);
  assert.match(plan.REAUTH_BODY, /Sign in again/);
});

test("the approval caveat shows until a sign-in has proven plan access", () => {
  assert.equal(plan.showApprovalNote(null), true);
  assert.equal(
    plan.showApprovalNote({
      phase: "signing_in",
      planUsage: false,
      selected: false,
    }),
    true,
  );
  assert.equal(
    plan.showApprovalNote({
      phase: "connected",
      planUsage: false,
      selected: false,
    }),
    true,
    "connected without plan usage is not a working plan route",
  );
  assert.equal(
    plan.showApprovalNote({
      phase: "connected",
      planUsage: true,
      selected: false,
    }),
    false,
  );
  assert.match(plan.APPROVAL_NOTE, /not confirmed/);
});
