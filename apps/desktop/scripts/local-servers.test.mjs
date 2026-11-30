import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const wording = loadTs("localServers.ts");

const server = (over) => ({
  name: "Ollama",
  runtime: "ollama",
  origin: "http://127.0.0.1:11434",
  state: "running",
  installed: true,
  canStart: false,
  models: [],
  recommended: "qwen2.5:3b",
  pullCommand: "ollama pull qwen2.5:3b",
  ...over,
});

test("an installed server that is not running offers Start, named for the app", () => {
  const stopped = server({ state: "stopped", canStart: true });
  assert.equal(
    wording.stoppedNote(stopped),
    "Ollama is installed but not running.",
  );
  assert.equal(wording.startLabel(stopped, false), "Start Ollama");
  assert.equal(
    wording.startLabel({ name: "LM Studio" }, false),
    "Start LM Studio",
  );
  assert.equal(wording.startLabel(stopped, true), "Starting…");
});

test("an installed app Jargon cannot start says to open it, not to wait", () => {
  const note = wording.stoppedNote(
    server({ name: "LM Studio", state: "stopped", canStart: false }),
  );
  assert.match(note, /Open it and start its server/);
});

test("a running server with no models says so", () => {
  assert.equal(
    wording.noModelsNote(server()),
    "Ollama is running but has no models yet.",
  );
});

test("the line after a look: nothing answered, or what is not installed", () => {
  assert.match(
    wording.lookedNote([
      server({ state: "not_installed", installed: false }),
      server({ name: "LM Studio", state: "not_installed", installed: false }),
    ]),
    /No server answered/,
  );
  const note = wording.lookedNote([
    server({ models: [{ id: "qwen2.5:3b" }] }),
    server({ name: "LM Studio", state: "not_installed", installed: false }),
  ]);
  assert.match(note, /on this Mac only/);
  assert.match(note, /Not installed: LM Studio\./);
  // A stopped but installed app is something to start, not a missing one.
  assert.doesNotMatch(
    wording.lookedNote([server({ state: "stopped", canStart: true })]),
    /No server answered|Not installed/,
  );
});
