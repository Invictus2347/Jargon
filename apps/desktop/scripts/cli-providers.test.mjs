import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const cli = loadTs("cliProviders.ts");
const panel = loadTs("providerPanel.ts");

const tool = (over = {}) => ({
  id: "grok",
  name: "Grok",
  installed: true,
  runnable: true,
  path: "/x/grok",
  version: "0.2",
  signedIn: null,
  login: "grok login",
  supportsModel: true,
  model: null,
  ...over,
});

test("each detected tool reads as not found, installed, logged in or signed out", () => {
  assert.equal(cli.cliPill(undefined), "Checking…");
  assert.equal(cli.cliPill(tool({ installed: false })), "Not found");
  assert.equal(
    cli.cliPill(tool({ runnable: false })),
    "Installed, did not run",
  );
  assert.equal(cli.cliPill(tool({ signedIn: true })), "Installed · logged in");
  assert.equal(
    cli.cliPill(tool({ signedIn: false })),
    "Installed · signed out",
  );
  assert.equal(cli.cliPill(tool()), "Installed · not tested yet");
});

test("Claude Code is never shown as signed out: its API-key setups work without a login", () => {
  const claude = tool({ id: "claude", name: "Claude Code", signedIn: false });
  assert.equal(cli.cliPill(claude), "Installed · not tested yet");
  assert.equal(cli.cliReady(claude), true);
});

test("a tool that says it is signed out cannot be chosen, one that cannot say can", () => {
  assert.equal(cli.cliReady(tool({ signedIn: false })), false);
  assert.equal(cli.cliReady(tool({ signedIn: null })), true);
  assert.equal(cli.cliReady(tool({ signedIn: true })), true);
  assert.equal(cli.cliReady(tool({ runnable: false })), false);
  assert.equal(cli.cliReady(tool({ installed: false })), false);
  assert.equal(cli.cliReady(undefined), false);
  assert.equal(cli.anyCliReady([tool({ installed: false })]), false);
  assert.equal(cli.anyCliReady([tool({ installed: false }), tool()]), true);
  assert.equal(cli.anyCliReady(null), false);
});

test("a missing or signed-out tool says what to do, using its own login command", () => {
  assert.match(
    cli.cliNote(tool({ installed: false })),
    /Install Grok yourself.*`grok login`/,
  );
  assert.match(cli.cliNote(tool({ signedIn: false })), /Run `grok login`/);
  assert.equal(cli.cliNote(tool({ signedIn: true })), "");
});

test("installed tools are listed before missing ones, keeping the native order", () => {
  const list = [
    tool({ id: "a", installed: false }),
    tool({ id: "b" }),
    tool({ id: "c", installed: false }),
    tool({ id: "d" }),
  ];
  assert.deepEqual(
    Array.from(cli.orderCliStatuses(list), (item) => item.id),
    ["b", "d", "a", "c"],
  );
});

test("latency above about 5 s is called slow for hotkeys", () => {
  assert.equal(cli.latencyNote(900), "");
  assert.equal(cli.latencyNote(5000), "");
  assert.equal(cli.latencyNote(5001), " (slow for hotkeys)");
  const rust = readFileSync(
    fileURLToPath(new URL("../src-tauri/src/local_cli.rs", import.meta.url)),
    "utf8",
  );
  const native = /pub const SLOW_MILLIS: u64 = ([\d_]+);/.exec(rust);
  assert.ok(native, "Rust threshold exists");
  assert.equal(Number(native[1].replaceAll("_", "")), cli.SLOW_CLI_MS);
});

test("the hotkey list names the tool in use and says only Claude Code can be allowed to send", () => {
  const claude = panel.modeUses("claude", false, {
    name: "Claude Code",
    canAllowHotkeys: true,
  });
  assert.match(claude[1].uses, /Claude Code.*after you allow hotkey sending/);
  const grok = panel.modeUses("claude", false, {
    name: "Grok",
    canAllowHotkeys: false,
  });
  assert.match(grok[1].uses, /Grok.*after you press Send in Jargon/);
  assert.doesNotMatch(grok[1].uses, /allow hotkey sending/);
  assert.equal(grok[1].sends, true);
  // The old two-argument call is unchanged.
  assert.equal(panel.modeUses("claude", true)[1].state, "ready");
});

test("every Rust adapter id is a tool the page can name", () => {
  const rust = readFileSync(
    fileURLToPath(new URL("../src-tauri/src/local_cli.rs", import.meta.url)),
    "utf8",
  );
  const ids = [...rust.matchAll(/^\s+id: "([a-z]+)",$/gm)].map((m) => m[1]);
  assert.deepEqual(ids, [
    "claude",
    "codex",
    "grok",
    "antigravity",
    "gemini",
    "cursor",
    "opencode",
    "copilot",
    "qwen",
    "kimi",
  ]);
});

/** A window and document whose listeners the test fires by hand. */
function fakeTarget() {
  const listeners = { win: new Map(), doc: new Map() };
  const side = (map) => ({
    addEventListener: (type, fn) => map.set(type, fn),
    removeEventListener: (type, fn) => {
      if (map.get(type) === fn) map.delete(type);
    },
  });
  const doc = { visibilityState: "visible", ...side(listeners.doc) };
  return {
    target: { win: side(listeners.win), doc },
    fire: (where, type) => listeners[where].get(type)?.(),
    doc,
    listeners,
  };
}

test("the CLI panes re-read when the window comes back, not on a timer", () => {
  const fake = fakeTarget();
  let calls = 0;
  const stop = cli.onReturn(() => calls++, fake.target);
  assert.equal(calls, 0, "nothing runs until the person comes back");
  fake.fire("win", "focus");
  assert.equal(calls, 1);
  fake.doc.visibilityState = "hidden";
  fake.fire("doc", "visibilitychange");
  assert.equal(calls, 1, "hiding the window does not refresh");
  fake.doc.visibilityState = "visible";
  fake.fire("doc", "visibilitychange");
  assert.equal(calls, 2);
  stop();
  assert.equal(fake.listeners.win.size + fake.listeners.doc.size, 0);
  fake.fire("win", "focus");
  assert.equal(calls, 2, "a closed pane stops listening");
});

test("each tool says whether it can act and whether it keeps a transcript", () => {
  assert.equal(
    cli.cliSafety(
      tool({ id: "claude", tools: "disabled", noTranscript: true }),
    ),
    "Tools turned off · keeps no transcript",
  );
  assert.equal(
    cli.cliSafety(tool({ tools: "read-only", noTranscript: false })),
    "Read-only mode · may keep a transcript of each request on disk",
  );
  assert.equal(
    cli.cliSafety(tool({ tools: "not enforced" })),
    "Tools only asked not to run · may keep a transcript of each request on disk",
  );
  assert.equal(
    cli.cliSafety(tool()),
    "",
    "nothing claimed without native facts",
  );
});

test("Check again refreshes the route rows, and choosing Claude Code waits for its warm process", () => {
  const pane = readFileSync(
    fileURLToPath(new URL("../src/LocalCliPane.tsx", import.meta.url)),
    "utf8",
  );
  const recheck = pane.slice(pane.indexOf("const recheck = "));
  assert.match(
    recheck.slice(0, recheck.indexOf("};")),
    /refreshRoute\(\)/,
    "Check again also re-reads ready state and the active row",
  );
  assert.match(pane, /action: "await_warm"/);
});
