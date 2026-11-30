import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const calls = [];
const {
  testConnection,
  describeConnectionTest,
  describeConnectionTestFailure,
} = loadTs("connectionTest.ts", undefined, {
  "@tauri-apps/api/core": {
    invoke: async (command, args) => {
      calls.push([command, JSON.parse(args.payload)]);
      return { ok: true };
    },
  },
});

test("the test is one closed command sent to the route's own host, with no key", async () => {
  for (const route of ["direct_ipc", "anthropic_ipc", "router_ipc"]) {
    calls.length = 0;
    await testConnection(route);
    assert.deepEqual(calls, [[route, { kind: "test_connection" }]]);
  }
});

test("success needs ok:true with a latency; everything else reads as failure", () => {
  const good = {
    ok: true,
    provider: "OpenAI",
    model: "gpt-6-luna",
    reportedModel: "gpt-6-luna",
    latencyMs: 420,
    httpStatus: 200,
    message: "OpenAI accepted gpt-6-luna in 420 ms.",
  };
  const view = describeConnectionTest(good);
  assert.equal(view.tone, "ok");
  assert.equal(view.text, good.message);
  for (const bad of [
    {
      ...good,
      ok: false,
      httpStatus: 404,
      message:
        "OpenAI returned HTTP 404. The model was not found for this key.",
    },
    { ...good, latencyMs: undefined },
    null,
    "ok",
    {},
    { ok: true },
  ]) {
    assert.equal(
      describeConnectionTest(bad).tone,
      "error",
      JSON.stringify(bad),
    );
  }
  assert.match(
    describeConnectionTest({ ok: false, model: "m", message: "HTTP 401" }).text,
    /401/,
  );
});

test("a failure before any request (no key, Keychain denied) is shown as text", () => {
  assert.match(describeConnectionTestFailure("No key is loaded."), /No key/);
  assert.match(describeConnectionTestFailure(new Error("boom")), /boom/);
  assert.ok(describeConnectionTestFailure("").length > 0);
});

test("the button is wired to every API-key route and never calls the host on mount", () => {
  const read = (file) =>
    readFileSync(
      fileURLToPath(new URL(`../src/${file}`, import.meta.url)),
      "utf8",
    );
  assert.match(read("DirectApiPane.tsx"), /testConnection\("direct_ipc"\)/);
  assert.match(read("OpenRouterPane.tsx"), /testConnection\("router_ipc"\)/);
  assert.match(read("AnthropicPane.tsx"), /testConnection\("anthropic_ipc"\)/);
  const row = read("features/TestConnection.tsx");
  assert.doesNotMatch(row, /useEffect/, "a test is sent only by a click");
  assert.match(row, /onClick=\{\(\) => void click\(\)\}/);
});
