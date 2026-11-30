import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const exports = loadTs("firstRunLogic.ts");
const {
  FIRST_RUN_STEPS,
  RELAUNCH_AFTER_MS,
  accessibilityRecovery,
  choiceState,
  cliToFix,
  clearProgress,
  orderedChoices,
  saveAttempt,
  saveStep,
  savedAttempt,
  savedStep,
  isFiller,
  savePersona,
  savedPersona,
  lessonStat,
  practiceKey,
  practiceOutcome,
  detectedTool,
  recommendedChoice,
  downloadSize,
  toolName,
  savedAskEachTime,
  saveAskEachTime,
  practiceReps,
  rewardStats,
  rewriteLines,
} = exports;

function memory() {
  const map = new Map();
  return {
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => map.set(k, String(v)),
    removeItem: (k) => map.delete(k),
  };
}

test("a relaunch resumes onboarding at the step the user left", () => {
  const store = memory();
  assert.equal(savedStep(store), 0, "fresh install starts at the hook");
  saveStep(store, FIRST_RUN_STEPS.indexOf("accessibility"));
  assert.equal(FIRST_RUN_STEPS[savedStep(store)], "accessibility");
  saveStep(store, 99);
  assert.equal(savedStep(store), FIRST_RUN_STEPS.length - 1);
  clearProgress(store);
  assert.equal(savedStep(store), 0, "finishing setup forgets the step");
  assert.equal(savedStep(null), 0, "no storage still starts cleanly");
});

test("Accessibility offers a relaunch only after the user comes back still untrusted", () => {
  const asked = { requestedAt: 1_000, relaunched: false };
  const at = (now, focused = true, trusted = false, attempt = asked) =>
    accessibilityRecovery({ trusted, attempt, now, focused });
  assert.equal(
    at(50_000, true, false, { requestedAt: null, relaunched: false }),
    "wait",
  );
  assert.equal(
    at(1_000 + RELAUNCH_AFTER_MS - 1),
    "wait",
    "macOS gets a grace period",
  );
  assert.equal(at(60_000, false), "wait", "still in System Settings");
  assert.equal(at(60_000), "relaunch");
  assert.equal(at(60_000, true, true), "wait", "a working grant never nags");
});

test("a relaunch that did not help ends the loop with the reset fix, not another relaunch", () => {
  const store = memory();
  saveAttempt(store, { requestedAt: 5, relaunched: true });
  const attempt = savedAttempt(store);
  assert.equal(
    accessibilityRecovery({ trusted: false, attempt, now: 6, focused: true }),
    "reset",
  );
  assert.equal(
    accessibilityRecovery({ trusted: true, attempt, now: 6, focused: true }),
    "wait",
  );
  store.setItem("jargon.first-run.accessibility", "{not json");
  assert.deepEqual(
    { ...savedAttempt(store) },
    { requestedAt: null, relaunched: false },
  );
});

test("a detected Claude Code install is offered first", () => {
  const order = orderedChoices([
    { id: "claude", installed: true, runnable: true, signedIn: null },
  ]);
  assert.equal(order[0], "claude");
  assert.equal(order.at(-1), "local", "tiles that need setup follow");
  assert.equal(orderedChoices(null).length, 4);
  const missing = orderedChoices([
    { id: "claude", installed: false, signedIn: null },
  ]);
  assert.equal(missing.at(-1), "claude", "a missing CLI sinks to the end");
});

test("Claude Code is offered when it runs, whatever its sign-in method, but only called Ready when a sign-in is reported", () => {
  // An API-key or provider install can report no login; its methods are not ours to restrict.
  const state = (signedIn) =>
    choiceState("claude", [
      { id: "claude", installed: true, runnable: true, signedIn },
    ]);
  assert.equal(state(true), "ready");
  assert.equal(state(false), "untested");
  assert.equal(state(null), "untested");
  assert.equal(
    choiceState("claude", [
      { id: "claude", installed: true, runnable: false, signedIn: true },
    ]),
    "broken",
    "installed but not runnable is not offered as ready",
  );
});

test("first run never says Ready for a Claude Code that reported no sign-in", () => {
  const state = (signedIn) =>
    choiceState("claude", [
      { id: "claude", installed: true, runnable: true, signedIn },
    ]);
  assert.equal(state(true), "ready");
  assert.equal(state(false), "untested");
  assert.equal(state(null), "untested");
  const order = orderedChoices([
    { id: "claude", installed: true, runnable: true, signedIn: false },
  ]);
  assert.equal(order[0], "claude", "a runnable install is still offered first");
});

test("the own-CLI tile stands for every detected tool, not only Claude Code", () => {
  const codex = (over = {}) => ({
    id: "codex",
    name: "Codex",
    installed: true,
    runnable: true,
    signedIn: true,
    login: "codex login",
    ...over,
  });
  const claudeMissing = { id: "claude", installed: false, signedIn: null };
  assert.equal(choiceState("claude", [claudeMissing, codex()]), "ready");
  assert.equal(orderedChoices([claudeMissing, codex()])[0], "claude");
  assert.equal(
    choiceState("claude", [claudeMissing, codex({ signedIn: null })]),
    "untested",
  );
  assert.equal(
    choiceState("claude", [claudeMissing, codex({ signedIn: false })]),
    "broken",
    "a tool that says it is signed out cannot be chosen",
  );
  assert.equal(
    choiceState("claude", [claudeMissing, codex({ runnable: false })]),
    "broken",
  );
  assert.equal(choiceState("claude", [claudeMissing]), "missing");
  assert.equal(
    JSON.stringify(cliToFix([claudeMissing, codex({ signedIn: false })])),
    JSON.stringify({ name: "Codex", login: "codex login" }),
    "the hint names the found tool's own sign-in command",
  );
  assert.equal(cliToFix([claudeMissing]), null);
});

test("the practice reward counts the user's own fillers and how much shorter it got", () => {
  const said = "um so can you like fix the uh login page";
  assert.equal(isFiller("Um,"), true);
  assert.equal(isFiller("login"), false);
  const stats = rewardStats(said, "Fix the login page.");
  assert.equal(stats.fillers, 4);
  assert.ok(stats.shorter > 40 && stats.shorter < 60);
  assert.equal(
    rewardStats("fix it", "Please fix the issue now.").shorter,
    0,
    "a longer rewrite never claims to be shorter",
  );
});

test("a structured rewrite renders as a list, like the hook demo", () => {
  const lines = rewriteLines(
    "Fix Google sign-in.\n1. Reproduce it.\n- Add a test.",
  );
  assert.deepEqual(
    JSON.parse(JSON.stringify(lines.map((l) => [l.kind, l.marker, l.text]))),
    [
      ["line", "", "Fix Google sign-in."],
      ["item", "1.", "Reproduce it."],
      ["item", "-", "Add a test."],
    ],
  );
});

test("the lesson stat only ever argues for Jargon", () => {
  const stat = lessonStat([
    {
      said: "um so like fix it",
      wrote: "Fix the login page and add a regression test.",
      seconds: 4,
      rewritten: true,
    },
    {
      said: "uh tell Sam I'm late",
      wrote: "Running late.",
      seconds: 2,
      rewritten: true,
    },
  ]);
  assert.equal(stat.fillers, 4);
  assert.equal(stat.words, 11);
  assert.equal(
    stat.best.said,
    "um so like fix it",
    "the closer shows the take with the most fillers cut",
  );
  assert.equal(
    stat.saved,
    Math.round((11 / 40) * 60 - 6),
    "vs typing the same text at 40 wpm",
  );
  const slow = lessonStat([
    { said: "fix it", wrote: "Fix it.", seconds: 30, rewritten: true },
  ]);
  assert.equal(
    slow.saved,
    null,
    "a slow take never reports negative or zero time saved",
  );
  assert.equal(lessonStat([]), null);
  const unmeasured = lessonStat([
    {
      said: "um fix it",
      wrote: "Fix the login page and add a regression test.",
      seconds: Infinity,
    },
  ]);
  assert.equal(unmeasured.saved, null, "no timestamps, no time-saved claim");
  assert.equal(unmeasured.words, 9);
});

test("the persona choice persists and rejects junk", () => {
  const store = memory();
  assert.equal(savedPersona(store), null);
  savePersona(store, "email");
  assert.equal(savedPersona(store), "email");
  store.setItem("jargon.first-run.persona", "poetry");
  assert.equal(savedPersona(store), null);
});

test("every persona practises the Prompt key exactly once", () => {
  for (const persona of ["prompts", "messages", "email", null]) {
    const kinds = practiceReps(persona).map((rep) => rep.kind);
    assert.equal(kinds.filter((kind) => kind === "prompt").length, 1, persona);
  }
});

test("only the prompt rep uses the Prompt key, and only with a text model", () => {
  assert.equal(practiceKey("prompt", true), "prompt");
  assert.equal(practiceKey("prompt", false), "dictation");
  for (const kind of ["message", "email", "own"])
    assert.equal(practiceKey(kind, true), "dictation", kind);
});

test("the Dictation key never triggers a rewrite in practice", () => {
  const outcome = (kind, entry, asked = false, canRewrite = true) =>
    practiceOutcome({ canRewrite, kind, entry, asked });
  // A plain or unmarked session lands as said, whatever the rep.
  for (const kind of ["message", "email", "own"])
    for (const entry of [null, "plain"])
      assert.equal(outcome(kind, entry), "plain", `${kind}/${entry}`);
  // A prompt rep recorded without the Prompt key waits for an explicit click.
  assert.equal(outcome("prompt", null), "choose");
  assert.equal(outcome("prompt", "plain"), "choose");
  assert.equal(outcome("prompt", "plain", true), "rewrite");
  // Only the Prompt key's native receipt rewrites by itself.
  assert.equal(outcome("prompt", "prompt"), "rewrite");
  assert.equal(outcome("message", "prompt"), "rewrite");
  // No text model: always honest plain dictation.
  assert.equal(outcome("prompt", "prompt", true, false), "plain");
  assert.equal(outcome("prompt", null, false, false), "plain");
});

test("practice starts with plain Dictation, then Prompt, and the closer shows its best take", () => {
  // The first thing that happens is "I talked and text appeared".
  for (const persona of ["prompts", "messages", "email", null])
    assert.equal(practiceReps(persona)[1].kind, "prompt", String(persona));
  assert.equal(practiceReps("prompts")[0].kind, "message");
  assert.equal(practiceReps("email")[0].kind, "email");
  assert.equal(practiceReps("messages")[0].kind, "message");
  assert.equal(practiceReps(null).at(-1).kind, "own");
  const takes = [
    {
      said: "um so uh like okay hey",
      wrote: "Hey.",
      seconds: 2,
      rewritten: true,
      kind: "message",
    },
    {
      said: "um fix login",
      wrote: "Fix login.\n1. Reproduce.",
      seconds: 2,
      rewritten: true,
      kind: "prompt",
    },
  ];
  assert.equal(
    lessonStat(takes, "prompt").best.wrote,
    "Fix login.\n1. Reproduce.",
  );
  assert.equal(lessonStat(takes).best.wrote, "Hey.");
  const plain = lessonStat([
    { said: "um hi", wrote: "um hi", seconds: 1, rewritten: false },
  ]);
  assert.equal(plain.reps, 1, "no rewriter still earns the streak and XP");
  assert.equal(plain.fillers, 0, "nothing was cut, so nothing is claimed");
  assert.equal(plain.best, null);
});

test("exactly one way to connect is recommended: this Mac, else the found tool, else ChatGPT", () => {
  const codex = {
    id: "codex",
    name: "Codex",
    installed: true,
    runnable: true,
    signedIn: true,
  };
  const none = [{ id: "claude", installed: false, signedIn: null }];
  assert.equal(recommendedChoice({ clis: [codex], localReady: true }), "local");
  assert.equal(
    recommendedChoice({ clis: [codex], localReady: false }),
    "claude",
  );
  assert.equal(recommendedChoice({ clis: none, localReady: false }), "chatgpt");
  assert.equal(recommendedChoice({ clis: null, localReady: false }), "chatgpt");
  // A tool that says it is signed out or did not run is not a recommendation.
  assert.equal(
    recommendedChoice({
      clis: [{ ...codex, signedIn: false }],
      localReady: false,
    }),
    "chatgpt",
  );
});

test("the tool a tile names is the one found, signed in first", () => {
  const tool = (id, name, signedIn) => ({
    id,
    name,
    installed: true,
    runnable: true,
    signedIn,
  });
  const found = detectedTool([
    tool("grok", "Grok", null),
    tool("codex", "Codex", true),
  ]);
  assert.equal(toolName(found), "Codex");
  assert.equal(toolName({ id: "grok", installed: true }), "grok");
  assert.equal(detectedTool([]), null);
  assert.equal(detectedTool(null), null);
});

test("a download size reads in GB or MB", () => {
  assert.equal(downloadSize(2497e6), "2.5 GB");
  assert.equal(downloadSize(1117e6), "1.1 GB");
  assert.equal(downloadSize(640e6), "640 MB");
});

test("choosing to be asked each time is remembered and cleared with the progress", () => {
  const store = memory();
  assert.equal(savedAskEachTime(store), false);
  saveAskEachTime(store, true);
  assert.equal(savedAskEachTime(store), true);
  clearProgress(store);
  assert.equal(savedAskEachTime(store), false, "finishing forgets it");
  saveAskEachTime(store, true);
  saveAskEachTime(store, false);
  assert.equal(savedAskEachTime(store), false);
});
