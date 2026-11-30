import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadTs } from "./load-ts.mjs";

/** providers-default.ts over a fake native host that records every call. */
function host(chatgpt) {
  const calls = [];
  const invoke = async (command, args = {}) => {
    calls.push([command, args.action ?? JSON.parse(args.payload ?? "{}").kind]);
    if (command !== "chatgpt_ipc") throw new Error("not connected");
    if (!(args.action in chatgpt)) throw new Error(`unexpected ${args.action}`);
    return chatgpt[args.action];
  };
  const module = loadTs("providers-default.ts", new Map(), {
    "@tauri-apps/api/core": { invoke },
  });
  const chatgptCalls = () =>
    calls.filter(([command]) => command === "chatgpt_ipc").map(([, a]) => a);
  return { module, chatgptCalls };
}

test("choosing ChatGPT never picks a model nobody chose", async () => {
  const { module, chatgptCalls } = host({
    status: { selectedModel: null },
    models: [{ slug: "first" }],
    select: {},
  });
  await assert.rejects(
    module.selectProvider("chatgpt"),
    /Choose a ChatGPT model/,
  );
  assert.deepEqual(chatgptCalls(), ["status"]);
});

test("choosing ChatGPT keeps the model the person chose", async () => {
  const { module, chatgptCalls } = host({
    status: { selectedModel: "chosen" },
    select: {},
  });
  await module.selectProvider("chatgpt");
  assert.deepEqual(chatgptCalls(), ["status", "select"]);
});

test("readiness reads only whether a sign-in is saved, never the tokens", async () => {
  const saved = host({ saved: { saved: true, needsReauth: false } });
  assert.equal((await saved.module.readyProviders()).chatgpt, true);
  assert.deepEqual(saved.chatgptCalls(), ["saved"]);
  const ended = host({ saved: { saved: true, needsReauth: true } });
  assert.equal((await ended.module.readyProviders()).chatgpt, false);
  const none = host({ saved: { saved: false, needsReauth: false } });
  assert.equal((await none.module.readyProviders()).chatgpt, false);
});

test("launch leaves a saved ChatGPT default to the native restore", async () => {
  const { module, chatgptCalls } = host({
    saved: { saved: true, needsReauth: false },
    status: { selectedModel: "chosen" },
    models: [{ slug: "chosen" }],
    select: {},
  });
  await module.restoreDefault("chatgpt");
  assert.deepEqual(chatgptCalls(), ["saved"]);
});

test("the preview host answers the presence check like the native one", () => {
  const source = readFileSync(
    fileURLToPath(new URL("../src/preview/handlers.ts", import.meta.url)),
    "utf8",
  );
  assert.match(
    source,
    /action === "saved"\)\s*return \{ saved: chatgpt\.phase === "connected", needsReauth: false \}/,
  );
});

test("signing in never chooses a ChatGPT model for the person", () => {
  const pane = readFileSync(
    fileURLToPath(new URL("../src/ChatgptPane.tsx", import.meta.url)),
    "utf8",
  );
  assert.doesNotMatch(pane, /preferredChatgptModel|planAssignment/);
  assert.doesNotMatch(pane, /available\[0\]/);
  assert.doesNotMatch(pane, /command\("select"/);
});
