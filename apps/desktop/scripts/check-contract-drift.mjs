import { readFileSync, writeFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import assert from "node:assert/strict";
const target = new URL("../src/generated/contracts.ts", import.meta.url);
const original = readFileSync(target, "utf8");
try {
  writeFileSync(target, original + "// Deliberate drift probe\n");
  const result = spawnSync(
    "cargo",
    [
      "run",
      "--locked",
      "-p",
      "jargon-desktop",
      "--example",
      "export-contracts",
      "--",
      "--check",
    ],
    { encoding: "utf8" },
  );
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stderr, /Generated contract drift/);
  assert.equal(
    readFileSync(target, "utf8"),
    original + "// Deliberate drift probe\n",
    "check must not rewrite user files",
  );
  console.log(
    "PASS: deliberate generated-contract mismatch fails without overwriting it.",
  );
} finally {
  writeFileSync(target, original);
}
