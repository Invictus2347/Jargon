import assert from "node:assert/strict";
import test from "node:test";
import { commandFix } from "../src/commandFix.ts";

test("every Command gate error maps to its one fix", () => {
  const expected = {
    context_setup: ["Turn on screen reading", "screen_settings"],
    // Keys and sign-ins live on the Providers page, not Models.
    context_model: ["Choose a model", "providers"],
    // Models marks the model that reads images; the vision error is not the permission error.
    context_vision: ["Choose a vision model", "vision_models"],
    context_accessibility: ["Allow Accessibility", "accessibility"],
    context_screen_recording: ["Allow Screen Recording", "screen_recording"],
    context_consent: ["Review sharing", "screen_settings"],
    context_provider_consent: ["Open Providers", "providers"],
  };
  for (const [code, [label, action]] of Object.entries(expected)) {
    assert.deepEqual(commandFix(code), { label, action }, code);
  }
});

test("a missing vision model and a missing Screen Recording grant are different fixes", () => {
  assert.notDeepEqual(
    commandFix("context_vision"),
    commandFix("context_screen_recording"),
  );
});

test("unavailable, unknown and missing codes get no fix button", () => {
  for (const code of [
    "context_unavailable",
    "something_else",
    "",
    undefined,
    null,
  ]) {
    assert.equal(commandFix(code), null, String(code));
  }
});
