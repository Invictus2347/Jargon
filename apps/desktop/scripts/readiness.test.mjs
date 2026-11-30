import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const exports = {};
runInNewContext(
  ts.transpileModule(
    readFileSync(
      fileURLToPath(new URL("../src/readiness.ts", import.meta.url)),
      "utf8",
    ),
    {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ES2021,
      },
    },
  ).outputText,
  { exports },
);
const { readiness, shortcutProblems, generalHeadline } = exports;

const good = {
  permissions: { microphone: "granted", accessibility: true },
  speechModelReady: true,
  shell: { shortcut_registered: true, shortcut_error: null },
};

test("only a fully healthy native state says Ready when you are", () => {
  const result = readiness(good);
  assert.equal(result.state, "ready");
  assert.equal(result.headline, "Ready when you are.");
});

test("untrusted Accessibility is never reported as ready", () => {
  const result = readiness({
    ...good,
    permissions: { microphone: "granted", accessibility: false },
  });
  assert.equal(result.state, "blocked");
  assert.equal(result.headline, "Jargon can’t type into your apps yet");
  assert.equal(result.fixPage, "Setup health");
  assert.deepEqual([...result.issues], ["accessibility"]);
});

test("microphone and model problems each get their own headline and fix", () => {
  for (const microphone of ["denied", "not_requested", "unavailable"]) {
    const result = readiness({
      ...good,
      permissions: { microphone, accessibility: true },
    });
    assert.equal(result.state, "blocked");
    assert.equal(result.headline, "Jargon can’t hear you yet");
  }
  const model = readiness({ ...good, speechModelReady: false });
  assert.equal(model.headline, "Jargon needs a speech model");
  assert.equal(model.fixPage, "Models");
});

test("a shortcut macOS refused blocks readiness, one still installing does not claim it", () => {
  const refused = readiness({
    ...good,
    shell: {
      shortcut_registered: false,
      shortcut_error: "Prompt shortcut could not be registered.",
    },
  });
  assert.equal(refused.state, "blocked");
  assert.deepEqual([...refused.issues], ["shortcut"]);
  // The fix must land where a shortcut can actually be changed.
  assert.equal(refused.fixPage, "General");
  const starting = readiness({
    ...good,
    shell: { shortcut_registered: false, shortcut_error: null },
  });
  assert.equal(starting.state, "checking");
});

test("snapshots that have not loaded are checking, never ready", () => {
  for (const missing of [
    { permissions: null },
    { speechModelReady: null },
    { shell: null },
  ]) {
    const result = readiness({ ...good, ...missing });
    assert.equal(result.state, "checking");
    assert.notEqual(result.headline, "Ready when you are.");
  }
});

test("several problems lead with the most important and count the rest", () => {
  const result = readiness({
    permissions: { microphone: "denied", accessibility: false },
    speechModelReady: false,
    shell: { shortcut_registered: true, shortcut_error: null },
  });
  assert.deepEqual(
    [...result.issues],
    ["microphone", "model", "accessibility"],
  );
  assert.equal(result.headline, "Jargon can’t hear you yet");
  assert.match(result.detail, /2 more things need attention/);
});

test("the General page takes its headline from readiness, not a constant", () => {
  const app = readFileSync(
    fileURLToPath(new URL("../src/App.tsx", import.meta.url)),
    "utf8",
  );
  assert.doesNotMatch(app, /General: "Ready when you are\./);
  // The headline still comes from readiness; a failed recording only overrides it.
  assert.match(app, /generalHeadline\(\s*readyState,/);
});

test("a dead Prompt or Command shortcut stops the headline claiming everything is ready", () => {
  const result = readiness({ ...good, inactiveModes: ["prompt"] });
  assert.equal(result.state, "partly");
  assert.equal(result.headline, "Dictation is ready");
  assert.match(result.detail, /Prompt shortcut isn’t active/);
  assert.equal(result.fixPage, "General");
  const both = readiness({ ...good, inactiveModes: ["prompt", "command"] });
  assert.match(both.detail, /Prompt and Command shortcuts aren’t active/);
  // A blocking problem still wins.
  assert.equal(
    readiness({
      ...good,
      speechModelReady: false,
      inactiveModes: ["prompt"],
    }).state,
    "blocked",
  );
});

test("the General headline follows the phase, never contradicting a failure", () => {
  const ready = readiness(good);
  assert.equal(generalHeadline(ready, "idle", false), "Ready when you are.");
  assert.equal(
    generalHeadline(ready, "failed", true),
    "That recording didn’t work",
  );
  assert.equal(generalHeadline(ready, "idle", true), "That didn’t work");
  assert.equal(generalHeadline(ready, "recording", false), "Listening");
  assert.equal(generalHeadline(ready, "ready", false), "Your words are ready");
  const blocked = readiness({ ...good, speechModelReady: false });
  assert.equal(generalHeadline(blocked, "idle", false), blocked.headline);
  assert.equal(generalHeadline(blocked, "ready", false), blocked.headline);
});

test("a refused hotkey is listed once, with the name the shell gave it", () => {
  const message =
    "Prompt shortcut (⌃ ⇧ P) could not be registered. Another app may already use it.";
  assert.deepEqual(
    [
      ...shortcutProblems({
        shortcut_error: message,
        mode_shortcut_error: message,
        contextual_shortcut_error: message,
      }),
    ],
    [message],
  );
  assert.deepEqual(
    [
      ...shortcutProblems({
        shortcut_error: null,
        mode_shortcut_error: "Prompt failed",
        contextual_shortcut_error: "Command failed",
      }),
    ],
    ["Prompt failed", "Command failed"],
  );
  assert.deepEqual([...shortcutProblems(null)], []);
});
