import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { loadTs } from "./load-ts.mjs";

const { MODES, MODE_NEEDS, AUTO_PROMPT, modeShortcuts, holdVerb } =
  loadTs("modes.ts");

const rust = readFileSync(
  fileURLToPath(
    new URL("../crates/jargon-vault/src/preferences.rs", import.meta.url),
  ),
  "utf8",
);
const constant = (name) =>
  new RegExp(`pub const ${name}: &str = "([^"]+)"`).exec(rust)?.[1];

test("the three modes ship with the defaults Rust registers", () => {
  const byId = Object.fromEntries(MODES.map((m) => [m.id, m]));
  assert.equal(
    byId.dictation.defaultShortcut,
    constant("DEFAULT_DICTATION_SHORTCUT"),
  );
  assert.equal(
    byId.prompt.defaultShortcut,
    constant("DEFAULT_PROMPT_SHORTCUT"),
  );
  assert.equal(
    byId.command.defaultShortcut,
    constant("DEFAULT_CONTEXTUAL_SHORTCUT"),
  );
});

test("each mode has exactly one name: Dictation, Prompt, Command", () => {
  assert.deepEqual(
    [...MODES.map((m) => m.name)],
    ["Dictation", "Prompt", "Command"],
  );
  assert.equal(MODE_NEEDS.dictation, null);
  assert.match(MODE_NEEDS.command, /permission/);
});

test("saved shortcuts feed the summary, with the live shell key winning", () => {
  const shown = modeShortcuts(
    {
      dictation_shortcut: "Control+Shift+Space",
      prompt_shortcut: null,
      contextual_shortcut: "Control+Shift+C",
    },
    "Alt+D",
  );
  assert.equal(shown.dictation, "Alt+D");
  assert.equal(shown.prompt, null);
  assert.equal(shown.command, "Control+Shift+C");
  assert.equal(holdVerb("toggle"), "Press");
  assert.equal(holdVerb("hold"), "Hold");
  assert.equal(holdVerb(null), "Hold");
});

test("Auto Prompt names the Services item and limit Rust registers", () => {
  const read = (path) =>
    readFileSync(fileURLToPath(new URL(path, import.meta.url)), "utf8");
  const plist = read("../src-tauri/Info.plist");
  const rules = read("../src-tauri/src/auto_prompt.rs");
  assert.ok(plist.includes(`<string>${AUTO_PROMPT.menuTitle}</string>`));
  assert.ok(
    rules.includes(`SERVICE_MENU_TITLE: &str = "${AUTO_PROMPT.menuTitle}"`),
  );
  assert.ok(rules.includes("MAX_SELECTION_CHARS: usize = 8_000"));
  assert.equal(AUTO_PROMPT.maxChars, 8000);
  assert.match(AUTO_PROMPT.howTo, /Services > Auto Prompt with Jargon/);
  assert.match(AUTO_PROMPT.blurb, /stays as it was/);
  assert.ok(plist.includes(`<string>${AUTO_PROMPT.copyMenuTitle}</string>`));
  assert.ok(
    rules.includes(
      `COPY_SERVICE_MENU_TITLE: &str = "${AUTO_PROMPT.copyMenuTitle}"`,
    ),
  );
  // Waiting for Send or a slow provider ends in Copy, not replacement.
  assert.match(AUTO_PROMPT.blurb, /Send in Jargon/);
  assert.match(AUTO_PROMPT.blurb, /ready to copy in Jargon/);
  assert.ok(AUTO_PROMPT.blurb.includes(AUTO_PROMPT.copyMenuTitle));
});
