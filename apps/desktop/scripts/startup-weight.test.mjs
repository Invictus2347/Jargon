import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const read = (name) =>
  readFileSync(
    fileURLToPath(new URL(`../src/${name}`, import.meta.url)),
    "utf8",
  );

test("first-run and Practice load on demand, not on every launch", () => {
  const app = read("App.tsx");
  assert.doesNotMatch(app, /^import .* from "\.\/FirstRunFlow";/m);
  assert.match(app, /import\("\.\/FirstRunFlow"\)/);
  const advanced = read("pages/AdvancedPage.tsx");
  assert.doesNotMatch(advanced, /^import Practice from/m);
  assert.match(advanced, /import\("\.\.\/Practice"\)/);
});

test("history subscribes to its events once, not on every page change", () => {
  const source = read("HistoryPane.tsx");
  // The long-lived listeners depend only on the stable refresh callback.
  assert.match(source, /\}, \[clearExpired\]\);/);
  assert.doesNotMatch(source, /\}, \[page, refresh\]\);/);
});
