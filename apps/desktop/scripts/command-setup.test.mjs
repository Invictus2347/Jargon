import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const { commandSetup, commandSetupLabel, displayRewriter } =
  loadTs("commandSetup.ts");

const ready = {
  captureOn: true,
  source: "readable_text",
  context: {
    rewriter: "claude",
    text_sharing: "granted",
    images: false,
    image_sharing: false,
  },
  accessibility: true,
  screenRecording: false,
};

test("the Command header says Needs setup until every visible piece is done", () => {
  assert.equal(commandSetupLabel(commandSetup(ready)), "On");
  const off = commandSetup({ ...ready, captureOn: false });
  assert.equal(commandSetupLabel(off), "Needs setup");
  assert.deepEqual([...off.todo], ["Turn on “Let Command read the screen”"]);
  const none = commandSetup({
    ...ready,
    captureOn: false,
    context: { ...ready.context, rewriter: null, text_sharing: null },
  });
  assert.equal(none.todo[0], "Connect a text model");
  assert.equal(none.ready, false);
});

test("an unapproved share shows as setup left even with reading switched on", () => {
  const ask = commandSetup({
    ...ready,
    context: { ...ready.context, text_sharing: "ask" },
  });
  assert.equal(ask.ready, false);
  assert.match(ask.todo[0], /Allow sharing screen text with Claude/);
  const provider = commandSetup({
    ...ready,
    context: { ...ready.context, text_sharing: "provider" },
  });
  assert.match(provider.todo[0], /Providers/);
  const local = commandSetup({
    ...ready,
    context: { ...ready.context, text_sharing: "local" },
  });
  assert.equal(local.ready, true, "a model on this Mac needs no approval");
});

test("Accessibility matters for text, Screen Recording for screenshots", () => {
  assert.deepEqual(
    [...commandSetup({ ...ready, accessibility: false }).todo],
    ["Allow Accessibility"],
  );
  const shot = { ...ready, source: "screenshot", accessibility: false };
  assert.deepEqual([...commandSetup(shot).todo], ["Allow Screen Recording"]);
  assert.equal(commandSetup({ ...shot, screenRecording: true }).ready, true);
});

test("the section names the selected provider and model, never a fixed brand", () => {
  const { describeRewriter } = loadTs("commandSetup.ts");
  const context = (provider, rewriter) => ({
    ...ready.context,
    provider,
    rewriter,
  });
  assert.equal(
    describeRewriter(context("ChatGPT sign-in", "gpt-6-luna")),
    "ChatGPT sign-in (GPT-6 luna)",
  );
  assert.equal(
    describeRewriter(context("On-device model", "Qwen3 4B")),
    "On-device model (Qwen3 4B)",
  );
  // A local model is never called Claude.
  assert.ok(
    !describeRewriter(context("Local server", "llama3")).includes("Claude"),
  );
  const ask = commandSetup({
    ...ready,
    context: { ...context("Codex", "gpt-6-luna"), text_sharing: "ask" },
  });
  assert.match(
    ask.todo[0],
    /Allow sharing screen text with Codex \(GPT-6 luna\)/,
  );
});

test("the vision summary says whether the model reads images, from native metadata only", () => {
  const { visionSummary, VISION_PROVIDERS } = loadTs("commandSetup.ts");
  const context = (vision) => ({
    ...ready.context,
    provider: "Anthropic API",
    rewriter: "claude-sonnet-5-5",
    images: vision === "yes",
    vision,
  });
  const yes = visionSummary(context("yes"));
  assert.equal(yes.state, "yes");
  assert.match(yes.text, /Anthropic API \(Claude Sonnet 5\.5\) reads images/);
  assert.match(yes.text, /attaches a screenshot/);
  const no = visionSummary(context("no"));
  assert.equal(no.state, "no");
  assert.match(no.text, /text-only/);
  // Unknown is not a guess in the model's favour.
  const unknown = visionSummary(context("unknown"));
  assert.equal(unknown.state, "unknown");
  assert.match(unknown.text, /counts as text-only/);
  assert.equal(visionSummary(undefined).state, "none");
  // Every provider with an image path is offered.
  assert.deepEqual(
    [...VISION_PROVIDERS].map((p) => p.label),
    ["OpenAI API", "OpenRouter", "Anthropic API", "ChatGPT sign-in"],
  );
});

test("provider names keep their own capitalisation", () => {
  assert.equal(displayRewriter("claude"), "Claude");
  assert.equal(displayRewriter("chatgpt"), "ChatGPT");
  assert.equal(displayRewriter("gpt-6-luna"), "GPT-6-luna");
  assert.equal(displayRewriter("Qwen3 4B"), "Qwen3 4B");
  assert.equal(displayRewriter(null), "your text model");
});
