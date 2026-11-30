import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const { healthRows, healthSummary } = loadTs("setupHealth.ts");

const speech = {
  status: {
    selectedModelId: "parakeet",
    models: [{ id: "parakeet", installed: true, verified: true }],
  },
  catalog: [{ id: "parakeet", name: "Parakeet V3 INT8" }],
};
const good = {
  permissions: {
    microphone: "granted",
    accessibility: true,
    screen_recording: false,
  },
  speech,
  shell: {
    shortcut: "Control+Shift+Space",
    shortcut_registered: true,
    shortcut_error: null,
    prompt_shortcut_registered: true,
    mode_shortcut_error: null,
    contextual_shortcut_registered: true,
    contextual_shortcut_error: null,
    jargon_available: true,
  },
  preferences: {
    prompt_shortcut: "Control+Shift+P",
    contextual_shortcut: "Control+Shift+C",
    contextual_capture_enabled: true,
    contextual_source: "readable_text",
  },
  command: { ready: true, todo: [] },
};
const row = (rows, id) => rows.find((r) => r.id === id);

test("every row is ready: the summary says Ready and no row has a Fix", () => {
  const rows = healthRows(good);
  const summary = healthSummary(rows);
  assert.equal(summary.state, "ready");
  assert.equal(summary.headline, "Ready");
  assert.equal(rows.filter((r) => r.status === "attention").length, 0);
  // Screen Recording is not needed for text reading, so it is "off", not a problem.
  assert.equal(row(rows, "screen-recording").status, "off");
});

test("an inactive Prompt shortcut keeps the summary from saying Ready", () => {
  const rows = healthRows({
    ...good,
    shell: { ...good.shell, prompt_shortcut_registered: false },
  });
  const summary = healthSummary(rows);
  assert.notEqual(summary.state, "ready");
  assert.notEqual(summary.headline, "Ready");
  assert.equal(summary.state, "partly");
  assert.match(summary.headline, /Dictation is ready/);
  assert.equal(summary.attention, 1);
  assert.deepEqual(row(rows, "prompt-shortcut").fix.target, "prompt-shortcut");
});

test("the Prompt row says why: not set, or the native error", () => {
  const unset = healthRows({
    ...good,
    shell: { ...good.shell, prompt_shortcut_registered: false },
    preferences: { ...good.preferences, prompt_shortcut: null },
  });
  assert.match(row(unset, "prompt-shortcut").detail, /Not set/);
  assert.equal(row(unset, "prompt-shortcut").fix.label, "Set");
  const failed = healthRows({
    ...good,
    shell: {
      ...good.shell,
      prompt_shortcut_registered: false,
      mode_shortcut_error: "Another app owns ⌃⇧P",
    },
  });
  assert.equal(row(failed, "prompt-shortcut").detail, "Another app owns ⌃⇧P");
});

test("every row that is not ready offers a Fix to its own control", () => {
  const rows = healthRows({
    permissions: {
      microphone: "denied",
      accessibility: false,
      screen_recording: false,
    },
    speech: { status: { selectedModelId: null, models: [] }, catalog: [] },
    shell: {
      ...good.shell,
      shortcut_registered: false,
      prompt_shortcut_registered: false,
      contextual_shortcut_registered: false,
      jargon_available: false,
    },
    preferences: good.preferences,
    command: { ready: false, todo: ["Connect a text model"] },
  });
  const targets = Object.fromEntries(
    rows
      .filter((r) => r.status !== "ready")
      .map((r) => [r.id, r.fix && r.fix.target]),
  );
  assert.deepEqual(targets, {
    microphone: "microphone",
    "speech-model": "speech-model",
    "dictation-shortcut": "dictation-shortcut",
    accessibility: "accessibility",
    "text-model": "text-model",
    "prompt-shortcut": "prompt-shortcut",
    "command-shortcut": "command-shortcut",
    "command-access": "command-access",
    "screen-recording": "screen-recording",
  });
  const summary = healthSummary(rows);
  assert.equal(summary.state, "blocked");
  assert.match(summary.headline, /things need attention/);
});

test("Command screen access and Screen Recording read the real snapshots", () => {
  const notReady = healthRows({
    ...good,
    command: {
      ready: false,
      todo: ["Turn on “Let Command read the screen”", "Allow Accessibility"],
    },
  });
  const access = row(notReady, "command-access");
  assert.equal(access.status, "attention");
  assert.match(access.detail, /Turn on .*then Allow Accessibility/);
  // Screenshots chosen and Screen Recording off: now it is a real problem.
  const shots = healthRows({
    ...good,
    preferences: { ...good.preferences, contextual_source: "screenshot" },
  });
  assert.equal(row(shots, "screen-recording").status, "attention");
  const allowed = healthRows({
    ...good,
    permissions: { ...good.permissions, screen_recording: true },
  });
  assert.equal(row(allowed, "screen-recording").status, "ready");
});

test("the summary says what dictation can do, and what is left for Prompt and Command", () => {
  const partly = healthSummary(
    healthRows({
      ...good,
      shell: { ...good.shell, prompt_shortcut_registered: false },
    }),
  );
  assert.equal(partly.state, "partly");
  assert.equal(partly.detail, "One thing left for Prompt and Command");
  // Only the rows dictation needs are counted in the blocked headline.
  const blocked = healthSummary(
    healthRows({
      ...good,
      permissions: { ...good.permissions, accessibility: false },
      shell: { ...good.shell, prompt_shortcut_registered: false },
    }),
  );
  assert.equal(blocked.state, "blocked");
  assert.equal(blocked.headline, "One thing needs attention");
  assert.match(blocked.detail, /Fix it to dictate\. One thing more for Prompt/);
  const accessibility = healthRows({
    ...good,
    permissions: { ...good.permissions, accessibility: false },
  }).find((r) => r.id === "accessibility");
  assert.equal(accessibility.fix.label, "Open settings");
});
