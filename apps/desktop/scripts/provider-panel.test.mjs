import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const panel = loadTs("providerPanel.ts");
const conn = loadTs("connectionTest.ts", undefined, {
  "@tauri-apps/api/core": { invoke: async () => ({}) },
});

test("Dictate never uses a model; Prompt and Command use the one connected rewriter", () => {
  const [dictate, prompt, command] = panel.modeUses("chatgpt", true);
  assert.equal(dictate.mode, "Dictation");
  assert.equal(dictate.sends, false);
  assert.equal(dictate.state, "no_model_needed");
  for (const use of [prompt, command]) {
    assert.match(use.uses, /ChatGPT/);
    assert.equal(use.sends, true);
    assert.equal(use.state, "ready");
  }
});

test("without consent a remote hotkey is shown as needing permission, never as ready", () => {
  for (const id of ["chatgpt", "anthropic", "openai", "openrouter", "claude"]) {
    const [, prompt, command] = panel.modeUses(id, false);
    assert.equal(prompt.state, "needs_consent", id);
    assert.equal(command.state, "needs_consent", id);
  }
});

test("a local model needs no consent and a missing model says so", () => {
  const [, prompt] = panel.modeUses("local", false);
  assert.equal(prompt.state, "ready");
  assert.equal(prompt.sends, false);
  const [, none] = panel.modeUses(null, false);
  assert.equal(none.state, "needs_provider");
  assert.match(none.uses, /as dictated/);
});

test("consent maps each remote provider to its own saved flag and ignores local", () => {
  assert.equal(panel.autoSendKey("claude"), null, "unknown tool: no key");
  const pending = panel.hotkeyConsent("claude", { claude_code: true });
  assert.equal(pending.required, true);
  assert.equal(pending.granted, false);
  assert.equal(pending.key, null);
  assert.equal(panel.autoSendKey("claude", "claude"), "claude_code");
  assert.equal(panel.autoSendKey("claude", "grok"), "grok");
  assert.equal(panel.autoSendKey("claude", "codex"), "codex");
  assert.equal(panel.autoSendKey("claude", "unknown-tool"), null);
  assert.equal(
    panel.hotkeyConsent("claude", { claude_code: true }, "kimi").granted,
    false,
  );
  assert.equal(
    panel.hotkeyConsent("claude", { kimi: true }, "kimi").granted,
    true,
  );
  assert.equal(
    panel.hotkeyConsent("claude", { kimi: true }, "kimi").key,
    "kimi",
  );
  assert.equal(panel.autoSendKey("chatgpt"), "chatgpt");
  assert.equal(panel.autoSendKey("local"), null);
  const local = panel.hotkeyConsent("local", {});
  assert.equal(local.required, false);
  assert.equal(local.granted, true);
  assert.equal(panel.hotkeyConsent("chatgpt", {}).granted, false);
  assert.equal(panel.hotkeyConsent("chatgpt", { chatgpt: true }).granted, true);
  assert.equal(
    panel.hotkeyConsent("anthropic", { chatgpt: true }).granted,
    false,
    "one provider's permission does not carry to another",
  );
});

test("the consent copy says that hotkeys wait for Send without it", () => {
  for (const id of ["chatgpt", "anthropic", "openai", "openrouter", "claude"]) {
    const text = panel.consentCopy(id).join(" ");
    assert.match(text, /Waiting for your Send/, id);
    assert.match(text, /Prompt or Command/, id);
    assert.match(text, /turn this off/, id);
    assert.match(text, /as dictated/, id);
  }
  const chatgpt = panel.consentCopy("chatgpt").join(" ");
  assert.match(chatgpt, /usage limit/);
  assert.match(chatgpt, /25 seconds/);
});

test("the own-CLI route is labelled as the user's tool and as possibly outside Anthropic's terms", () => {
  assert.match(panel.OWN_CLI_WARNING, /installed yourself/);
  assert.match(panel.OWN_CLI_WARNING, /may fall outside the vendor/);
  assert.match(panel.OWN_CLI_WARNING, /Anthropic/);
  assert.match(panel.OWN_CLI_WARNING, /off the hotkeys until you allow/);
  assert.match(panel.consentCopy("claude").join(" "), /third-party terms/);
  assert.equal(panel.PROVIDER_BLURBS.claude.kind, "own_cli");
  assert.equal(panel.PANEL_ORDER.at(-1), "claude", "listed last, apart");
});

test("Claude is offered through an Anthropic key or OpenRouter, not a plan login", () => {
  assert.match(panel.PROVIDER_BLURBS.anthropic.note, /Pro or Max login/);
  assert.match(panel.PROVIDER_BLURBS.anthropic.note, /OpenRouter/);
  assert.equal(panel.PROVIDER_BLURBS.anthropic.kind, "api_key");
});

test("every provider says what its test does, local included", () => {
  for (const id of panel.PANEL_ORDER) {
    assert.ok(panel.TEST_SUPPORT[id].note.length > 20, id);
    assert.equal(panel.TEST_SUPPORT[id].tested, true, id);
  }
  assert.match(panel.TEST_SUPPORT.local.note, /tiny request/);
  assert.match(panel.TEST_SUPPORT.local.note, /how long it took/);
});

test("the model chosen at sign-in prefers a small fast one, else the first", () => {
  assert.equal(
    panel.preferredChatgptModel([{ slug: "gpt-big" }, { slug: "gpt-mini" }]),
    "gpt-mini",
  );
  assert.equal(
    panel.preferredChatgptModel([{ slug: "alpha" }, { slug: "beta" }]),
    "alpha",
  );
  assert.equal(panel.preferredChatgptModel([]), null);
});

test("the CLI test is shown in the same shape and a failure keeps its real text", () => {
  const ok = conn.cliTestResult(
    { ok: true, millis: 4200, reply: "ready" },
    "Your own CLI",
  );
  assert.equal(conn.describeConnectionTest(ok).tone, "ok");
  assert.match(ok.message, /4\.2 s/);
  assert.doesNotMatch(ok.message, /slow for hotkeys/);
  const slow = conn.cliTestResult(
    { ok: true, millis: 7400, reply: "ready" },
    "Grok",
  );
  assert.match(slow.message, /7\.4 s \(slow for hotkeys\)/);
  const warm = conn.cliTestResult(
    { ok: true, millis: 900, warm: true },
    "Claude Code",
  );
  assert.match(warm.message, /0\.9 s \(warm\)/);
  const bad = conn.cliTestResult(
    { ok: false, error: "Claude Code is not signed in." },
    "Your own CLI",
  );
  const view = conn.describeConnectionTest(bad);
  assert.equal(view.tone, "error");
  assert.equal(view.text, "Claude Code is not signed in.");
  for (const junk of [null, "ok", {}, { ok: true }, { ok: false }]) {
    assert.equal(
      conn.describeConnectionTest(conn.cliTestResult(junk, "x")).tone,
      "error",
      JSON.stringify(junk),
    );
  }
});

test("the ChatGPT test is one closed command on the ChatGPT host", async () => {
  const calls = [];
  const { testChatgptConnection } = loadTs("connectionTest.ts", undefined, {
    "@tauri-apps/api/core": {
      invoke: async (command, args) => {
        calls.push([command, args]);
        return { ok: true };
      },
    },
  });
  await testChatgptConnection();
  assert.equal(
    JSON.stringify(calls),
    JSON.stringify([["chatgpt_ipc", { action: "test" }]]),
  );
});

test("the time budget sits under the hotkey deadline, so the specific reason is shown", () => {
  const read = (path) =>
    readFileSync(fileURLToPath(new URL(path, import.meta.url)), "utf8");
  const inference = read("../src-tauri/src/chatgpt/inference.rs");
  const composition = read(
    "../src-tauri/src/runtime/composition/auto_rewrite.rs",
  );
  const budget = /TOTAL_BUDGET: Duration = Duration::from_secs\((\d+)\)/.exec(
    inference,
  );
  const deadline =
    /REWRITE_DEADLINE: Duration = Duration::from_secs\((\d+)\)/.exec(
      composition,
    );
  assert.ok(budget && deadline);
  assert.ok(Number(budget[1]) < Number(deadline[1]));
  assert.match(inference, /ErrorCode::Timeout/);
});
