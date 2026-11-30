import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const panel = loadTs("providerPanel.ts");
const plan = loadTs("chatgptPlanUi.ts");
const src = (file) =>
  readFileSync(new URL(`../src/${file}`, import.meta.url), "utf8");

test("privacy wording says what is sent and when, never 'after you preview'", () => {
  const rule = panel.sendingRule("Anthropic");
  assert.match(rule, /Dictation sends nothing/);
  assert.match(rule, /Prompt and Command send your words to Anthropic/);
  assert.match(rule, /screen text or screenshot you allowed/);
  assert.match(rule, /only after you allow hotkey sending/);
  assert.match(rule, /otherwise after you press Send in Jargon/);
  assert.match(
    panel.sharingSwitchNote("OpenAI"),
    /send your words .* to OpenAI/,
  );
  for (const text of [plan.CONNECTED_NOTE, plan.PREVIEW_NOTE]) {
    assert.doesNotMatch(text, /you preview/);
    assert.match(text, /Dictation sends nothing/);
  }
  assert.match(plan.CONNECTED_NOTE, /allow hotkey sending/);
  for (const file of [
    "LocalCliPane.tsx",
    "AnthropicPane.tsx",
    "ProviderConnect.tsx",
    "DirectApiSettings.tsx",
  ]) {
    assert.doesNotMatch(
      src(file),
      /after you preview it|always see a\s+preview/,
      file,
    );
  }
});

test("the consent copy names who receives the text, not the credential", () => {
  assert.equal(panel.destinationName("anthropic"), "Anthropic");
  assert.equal(panel.destinationName("openai"), "OpenAI");
  assert.equal(panel.destinationName("chatgpt"), "ChatGPT");
  const text = panel.consentCopy("anthropic").join(" ");
  assert.match(text, /to Anthropic\./);
  assert.doesNotMatch(text, /Anthropic key/);
  assert.match(text, /Dictation never sends anything/);
  assert.match(panel.consentSummary("OpenAI", false), /wait for your Send/);
  assert.match(panel.consentSummary("OpenAI", true), /the moment you let go/);
});

test("the Providers list names Dictation and says it uses the on-device speech model", () => {
  const [dictation] = panel.modeUses(null, false);
  assert.equal(dictation.mode, "Dictation");
  assert.match(dictation.uses, /speech model on this Mac/);
  assert.doesNotMatch(dictation.uses, /^No model/);
});

test("practice only composes when the session is a Prompt rewrite", () => {
  const source = src("FirstRunPractice.tsx");
  assert.match(source, /!said \|\| !wantsRewrite \|\| fired\.current/);
  assert.doesNotMatch(source, /!said \|\| !props\.canRewrite \|\| fired/);
  assert.doesNotMatch(source, /cleans your words up the way Prompt does/);
});
