import assert from "node:assert/strict";
import test from "node:test";
import {
  effectiveSessionPreferences,
  sessionModeEntry,
} from "../src/sessionEntry.ts";
import { preferences, snapshotFor } from "../src/preview/fixtures.ts";

test("Prompt receipt displays Jargon + Prompt with saved Dictate/Fluent defaults unchanged", () => {
  const saved = {
    ...preferences(),
    mode: "dictate",
    output_intent: "fluent_writing",
    tone: "warm",
    context_enabled: false,
  };
  const before = structuredClone(saved);
  const snapshot = snapshotFor("ready", 20, "prompt");
  const actual = effectiveSessionPreferences(saved, snapshot, false);
  assert.equal(sessionModeEntry(snapshot), "prompt");
  assert.equal(actual.mode, "jargon");
  assert.equal(actual.output_intent, "prompt");
  assert.equal(actual.tone, "warm");
  assert.equal(actual.context_enabled, false);
  assert.deepEqual(saved, before);
  assert.equal(
    effectiveSessionPreferences(saved, snapshotFor("ready", 21), false),
    saved,
  );
});
test("Plain changes only session mode, and stale or cleared receipts never leak", () => {
  const saved = {
    ...preferences(),
    mode: "jargon",
    output_intent: "fluent_writing",
    mappings_enabled: true,
  };
  const snapshot = snapshotFor("ready", 10, "plain");
  assert.deepEqual(effectiveSessionPreferences(saved, snapshot, false), {
    ...saved,
    mode: "dictate",
  });
  assert.equal(sessionModeEntry({ ...snapshot, generation: 2 }), null);
  assert.equal(sessionModeEntry({ ...snapshot, session: null }), null);
  assert.equal(sessionModeEntry(snapshotFor("cancelled", 11, "prompt")), null);
  assert.equal(sessionModeEntry({ ...snapshot, mode_entry: undefined }), null);
  assert.equal(
    effectiveSessionPreferences(saved, { ...snapshot, generation: 2 }, false),
    saved,
  );
});
