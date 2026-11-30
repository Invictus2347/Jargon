import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";

const src = new URL("../src/", import.meta.url).pathname;
const walk = (dir) =>
  readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? walk(path) : [path];
  });

// The browser preview fakes the native bridge. If any shipped module imported
// it, fake data could reach a production bundle, so only the guarded dynamic
// import in main.tsx may reference it.
test("only main.tsx, behind __JARGON_PREVIEW__, reaches src/preview", () => {
  for (const file of walk(src).filter(
    (f) => /\.tsx?$/.test(f) && !f.includes("/preview/"),
  )) {
    const text = readFileSync(file, "utf8");
    if (file.endsWith("/main.tsx")) {
      assert.match(
        text,
        /if \(__JARGON_PREVIEW__\) \{\s*void import\("\.\/preview\/boot"\)/,
      );
    } else assert.doesNotMatch(text, /preview\/(boot|handlers|tauri-)/, file);
  }
});

test("mock bridge aliases are dev-server only", () => {
  const config = readFileSync(
    new URL("../vite.config.ts", import.meta.url),
    "utf8",
  );
  assert.match(
    config,
    /command === "serve" && process\.env\.VITE_PREVIEW === "1"/,
  );
});
