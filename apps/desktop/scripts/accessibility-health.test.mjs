import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const load = (file) => {
  const path = fileURLToPath(new URL(`../src/${file}`, import.meta.url));
  return readFileSync(path, "utf8");
};
const exports = {};
runInNewContext(
  ts.transpileModule(load("accessibilityHealth.ts"), {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2021,
    },
  }).outputText,
  { exports },
);
const {
  ACCESSIBILITY_RESET_COMMAND,
  ACCESSIBILITY_RESET_STEPS,
  STALE_AFTER_MS,
  accessibilityRemedy,
  rememberTrusted,
  typingBlocked,
  wasTrusted,
} = exports;
const base = {
  trusted: false,
  everTrusted: false,
  saysItIsOn: false,
  askedAt: null,
  now: 0,
};

test("a grant macOS dropped after a rebuild gets the remove-and-add-again remedy, not another Allow", () => {
  // The night this was written: System Settings showed Jargon switched on, macOS
  // refused the running build, and "Allow" alone could never fix it.
  assert.equal(accessibilityRemedy({ ...base, everTrusted: true }), "stale");
  assert.equal(accessibilityRemedy({ ...base, saysItIsOn: true }), "stale");
  assert.equal(
    accessibilityRemedy({ ...base, askedAt: 1000, now: 1000 + STALE_AFTER_MS }),
    "stale",
  );
});

test("a first-time user is simply asked to allow, and is given time to do it", () => {
  assert.equal(accessibilityRemedy(base), "allow");
  assert.equal(
    accessibilityRemedy({
      ...base,
      askedAt: 1000,
      now: 1000 + STALE_AFTER_MS - 1,
    }),
    "allow",
  );
});

test("once macOS trusts Jargon there is nothing to fix, whatever happened before", () => {
  assert.equal(
    accessibilityRemedy({
      trusted: true,
      everTrusted: true,
      saysItIsOn: true,
      askedAt: 0,
      now: 1e9,
    }),
    "none",
  );
});

test("having been trusted is remembered across launches and survives a broken store", () => {
  const data = new Map();
  const store = {
    getItem: (key) => data.get(key) ?? null,
    setItem: (key, value) => data.set(key, value),
  };
  assert.equal(wasTrusted(store), false);
  rememberTrusted(store);
  assert.equal(wasTrusted(store), true);
  const broken = {
    getItem: () => {
      throw new Error("denied");
    },
    setItem: () => {
      throw new Error("denied");
    },
  };
  rememberTrusted(broken);
  assert.equal(wasTrusted(broken), false);
  assert.equal(wasTrusted(null), false);
});

test("a missing Accessibility grant means Jargon is not ready, but an unknown one is not an alarm", () => {
  // Typing is the product; a health page that called this optional hid the failure.
  assert.equal(typingBlocked({ accessibility: false }), true);
  assert.equal(typingBlocked({ accessibility: true }), false);
  assert.equal(typingBlocked(null), false);
});

test("the stale-grant hint is the exact tccutil command for the shipped bundle id", () => {
  assert.equal(
    ACCESSIBILITY_RESET_COMMAND,
    "tccutil reset Accessibility com.jargon.desktop",
  );
  assert.match(ACCESSIBILITY_RESET_STEPS, /Quit and reopen Jargon/);
  assert.match(ACCESSIBILITY_RESET_STEPS, /Allow Accessibility again/);
  const page = readFileSync(
    fileURLToPath(new URL("../src/pages/SetupHealthPage.tsx", import.meta.url)),
    "utf8",
  );
  // The hint renders inside the failing-state alert, not behind a state check.
  assert.match(page, /ACCESSIBILITY_RESET_COMMAND/);
  const config = readFileSync(
    fileURLToPath(new URL("../src-tauri/tauri.conf.json", import.meta.url)),
    "utf8",
  );
  assert.equal(JSON.parse(config).identifier, "com.jargon.desktop");
});
