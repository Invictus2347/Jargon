import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import ts from "typescript";

function load(name) {
  const exports = {};
  runInNewContext(
    ts.transpileModule(
      readFileSync(
        fileURLToPath(new URL(`../src/${name}`, import.meta.url)),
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
  return exports;
}
const { setVisibleInterval } = load("visibleInterval.ts");
const { sameValue, keepIfSame } = load("stable.ts");

/** Manual clock and a document whose visibility the test flips. */
function harness() {
  const listeners = new Set();
  const doc = {
    visibilityState: "visible",
    addEventListener: (_, fn) => listeners.add(fn),
    removeEventListener: (_, fn) => listeners.delete(fn),
  };
  let next = 1;
  const timers = new Map();
  const env = {
    doc,
    setInterval: (fn, ms) => {
      timers.set(next, { fn, ms });
      return next++;
    },
    clearInterval: (id) => timers.delete(id),
  };
  return {
    env,
    timers,
    listeners,
    tick: () => timers.forEach(({ fn }) => fn()),
    show: (state) => {
      doc.visibilityState = state;
      listeners.forEach((fn) => fn());
    },
  };
}

test("a hidden window runs no timer, so no native calls", () => {
  const h = harness();
  let calls = 0;
  const stop = setVisibleInterval(() => calls++, 1000, h.env);
  assert.equal(h.timers.size, 1);
  h.tick();
  assert.equal(calls, 1);
  h.show("hidden");
  assert.equal(h.timers.size, 0, "timer cleared while hidden");
  h.tick();
  assert.equal(calls, 1, "nothing polls a hidden window");
  stop();
});

test("returning to visible refreshes once at once, then resumes", () => {
  const h = harness();
  let calls = 0;
  setVisibleInterval(() => calls++, 1000, h.env);
  h.show("hidden");
  h.show("visible");
  assert.equal(calls, 1, "catch-up refresh on show");
  assert.equal(h.timers.size, 1);
  h.tick();
  assert.equal(calls, 2);
  h.show("visible");
  assert.equal(
    h.timers.size,
    1,
    "a repeated visible event never doubles the timer",
  );
});

test("starting while hidden waits for visibility; cancel removes everything", () => {
  const h = harness();
  h.env.doc.visibilityState = "hidden";
  let calls = 0;
  const stop = setVisibleInterval(() => calls++, 1000, h.env);
  assert.equal(h.timers.size, 0);
  assert.equal(h.listeners.size, 1);
  h.show("visible");
  assert.equal(calls, 1);
  stop();
  assert.equal(h.timers.size, 0, "no leaked timer");
  assert.equal(h.listeners.size, 0, "no leaked listener");
  h.show("hidden");
  h.show("visible");
  assert.equal(calls, 1, "a cancelled poll never fires again");
});

test("an unchanged native snapshot keeps its object identity", () => {
  const snapshot = {
    phase: "ready",
    session: { session_id: "a", generation: 2, revision_id: 1 },
    draft: "hello",
    list: [1, { x: null }],
  };
  const same = JSON.parse(JSON.stringify(snapshot));
  assert.equal(keepIfSame(same)(snapshot), snapshot);
  assert.notEqual(keepIfSame({ ...same, draft: "hello!" })(snapshot), snapshot);
  assert.equal(keepIfSame(same)(null), same);
  assert.equal(sameValue([1, 2], { 0: 1, 1: 2 }), false);
  assert.equal(sameValue({ a: undefined }, { b: undefined }), false);
  assert.equal(sameValue(null, {}), false);
});

test("every status poll of the window goes through the visibility gate", () => {
  const poll = [
    "AnthropicPane.tsx",
    "BundledPane.tsx",
    "CapabilityRegistryPane.tsx",
    "ChatgptPane.tsx",
    "ContextPane.tsx",
    "DirectApiPane.tsx",
    "OpenRouterPane.tsx",
    "PreparationPane.tsx",
    "ReplyPane.tsx",
    "useAppState.ts",
  ];
  for (const file of poll) {
    const source = readFileSync(
      fileURLToPath(new URL(`../src/${file}`, import.meta.url)),
      "utf8",
    );
    assert.doesNotMatch(
      source,
      /window\.setInterval/,
      `${file} polls a hidden window`,
    );
    assert.match(source, /setVisibleInterval/, file);
  }
});
