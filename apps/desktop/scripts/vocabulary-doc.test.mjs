import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { generate } from "./vocabulary-doc.mjs";

const script = fileURLToPath(new URL("./vocabulary-doc.mjs", import.meta.url));

function fixture() {
  const root = mkdtempSync(join(tmpdir(), "vocab-doc-"));
  const dir = join(root, "vocabulary");
  mkdirSync(dir);
  writeFileSync(
    join(dir, "game.json"),
    JSON.stringify([
      {
        term: "hitstop",
        means: "a brief freeze on impact",
        when: ["hitstop"],
        examples: ["freeze the game for a moment when a hit lands"],
        non_examples: ["add a pause menu"],
      },
      {
        term: "coyote time",
        means: "a grace window for jumping after leaving a ledge",
        when: ["ledge jump*"],
        examples: ["let them still jump | just after the ledge", "second"],
        non_examples: ["add a jump button"],
      },
    ]),
  );
  writeFileSync(
    join(dir, "interface.json"),
    JSON.stringify([
      {
        term: "skeleton screen",
        means: "a placeholder layout shown while content loads",
        when: ["grey boxes loading"],
        examples: ["show grey boxes while it loads"],
        non_examples: ["add a spinner"],
      },
    ]),
  );
  return { root, dir };
}

test("generates a deterministic glossary from a fixture", () => {
  const { dir } = fixture();
  const doc = generate(dir);
  assert.equal(doc, generate(dir));
  assert.match(doc, /^# Jargon vocabulary\n/);
  assert.ok(doc.indexOf("## Interface") < doc.indexOf("## Game development"));
  assert.match(doc, /- \[Interface\]\(#interface\) \(1 term\)/);
  assert.match(doc, /- \[Game development\]\(#game-development\) \(2 terms\)/);
  assert.ok(doc.includes("| You might say | Term | Meaning |"));
  // Sorted by term, first example only, pipes escaped.
  assert.ok(doc.indexOf("| coyote time |") < doc.indexOf("| hitstop |"));
  assert.ok(
    doc.includes(
      "| let them still jump \\| just after the ledge | coyote time |",
    ),
  );
  assert.ok(!doc.includes("| second"));
  assert.match(doc, /## Add a term/);
  assert.match(doc, /jargon-compose\/vocabulary\/README\.md/);
});

test("--check passes when current and fails when stale", () => {
  const { root, dir } = fixture();
  const out = join(root, "vocabulary.md");
  const run = (...args) =>
    spawnSync(process.execPath, [script, dir, "--out", out, ...args], {
      encoding: "utf8",
    });
  assert.notEqual(run("--check").status, 0, "missing file is stale");
  assert.equal(run().status, 0);
  assert.equal(readFileSync(out, "utf8"), generate(dir));
  assert.equal(run("--check").status, 0);
  writeFileSync(out, `${readFileSync(out, "utf8")}\nstale\n`);
  const stale = run("--check");
  assert.notEqual(stale.status, 0);
  assert.match(stale.stderr, /out of date/);
});
