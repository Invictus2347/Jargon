import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const panel = loadTs("providerPanel.ts");

test("a new cloud provider takes over only a model nobody chose", () => {
  // No model, or the Local model with no saved choice: connect assigns it.
  assert.equal(panel.assignPlan(null, null), "auto");
  assert.equal(panel.assignPlan("local", null), "auto");
  // The user already chose something: connecting only offers the button.
  assert.equal(panel.assignPlan("local", "local"), "offer");
  assert.equal(panel.assignPlan("chatgpt", null), "offer");
  assert.equal(panel.assignPlan("anthropic", "anthropic"), "offer");
});

test("the one action and the one notice use the same words everywhere", () => {
  assert.equal(panel.USE_FOR_MODES, "Use for Prompt & Command");
  assert.equal(
    panel.assignedNotice("Anthropic"),
    "Prompt and Command now use Anthropic.",
  );
});
