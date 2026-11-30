import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const path = fileURLToPath(
  new URL("../src/exportSelection.ts", import.meta.url),
);
const source = readFileSync(path, "utf8");
const compiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2021,
  },
}).outputText;
const exports = {};
runInNewContext(compiled, { exports, require: createRequire(path) });
const { resolveExportSelection } = exports;

test("library version changes require a fresh explicit export selection", () => {
  const library = {
    entries: [{ versionId: "new-a" }, { versionId: "current-b" }],
  };
  assert.equal(
    resolveExportSelection(library, ["old-a", "current-b"]).valid,
    false,
  );
  assert.deepEqual(
    Array.from(
      resolveExportSelection(library, ["current-b"]).entries,
      (entry) => entry.versionId,
    ),
    ["current-b"],
  );
  assert.equal(resolveExportSelection(library, ["current-b"]).valid, true);
  assert.equal(resolveExportSelection(null, ["current-b"]).valid, false);
  assert.equal(
    resolveExportSelection(library, ["current-b", "current-b"]).valid,
    false,
  );
});
