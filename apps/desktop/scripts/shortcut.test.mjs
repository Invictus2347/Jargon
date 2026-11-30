import assert from "node:assert/strict";
import test from "node:test";
import {
  detectPlatform,
  formatShortcut,
  heldParts,
  overlaps,
  parseAccelerator,
  recordDown,
  recordUp,
  setKeyLabels,
  shortcutParts,
  shortcutWarnings,
  startRecording,
  toAccelerator,
} from "../src/shortcut.ts";

// The stored accelerator is the Tauri string and must never change shape;
// these tests pin the display so a Mac user never sees "Alt+Space".
test("macOS shows glyph keycaps, Windows and Linux show words", () => {
  assert.equal(formatShortcut("Alt+Space", "mac"), "⌥ Space");
  assert.equal(formatShortcut("Alt+Space", "windows"), "Alt+Space");
  assert.equal(formatShortcut("Alt+Space", "linux"), "Alt+Space");
  assert.deepEqual(shortcutParts("Alt+Shift+Space", "mac"), [
    "⌥",
    "⇧",
    "Space",
  ]);
  assert.deepEqual(shortcutParts("Super+K", "mac"), ["⌘", "K"]);
  assert.deepEqual(shortcutParts("Super+K", "windows"), ["Win", "K"]);
  assert.deepEqual(shortcutParts("Super+K", "linux"), ["Super", "K"]);
});

test("modifiers display in the system order regardless of stored order", () => {
  assert.equal(formatShortcut("Shift+Super+Alt+Control+A", "mac"), "⌃ ⌥ ⇧ ⌘ A");
  assert.equal(formatShortcut("Shift+Control+A", "windows"), "Ctrl+Shift+A");
});

test("aliases and platform-relative modifiers resolve", () => {
  assert.equal(formatShortcut("Option+Space", "mac"), "⌥ Space");
  assert.equal(formatShortcut("Cmd+Shift+KeyK", "mac"), "⇧ ⌘ K");
  assert.equal(formatShortcut("CommandOrControl+K", "mac"), "⌘ K");
  assert.equal(formatShortcut("CommandOrControl+K", "windows"), "Ctrl+K");
  assert.equal(formatShortcut("Ctrl+ArrowUp", "mac"), "⌃ ↑");
  assert.equal(formatShortcut("Alt+Enter", "mac"), "⌥ ↩");
  assert.equal(formatShortcut("Alt+F5", "windows"), "Alt+F5");
});

test("unparseable values are shown verbatim rather than hidden", () => {
  assert.equal(formatShortcut("Banana+Space", "mac"), "Banana+Space");
  assert.equal(formatShortcut("", "mac"), "");
  assert.equal(parseAccelerator("Alt++", "mac"), null);
});

test("platform detection", () => {
  assert.equal(detectPlatform({ platform: "MacIntel" }), "mac");
  assert.equal(
    detectPlatform({ userAgent: "Mozilla/5.0 (Windows NT 10.0)" }),
    "windows",
  );
  assert.equal(detectPlatform({ platform: "Linux x86_64" }), "linux");
});

// Feed a sequence of physical key events ("+Code" down, "-Code" up) to the
// recorder; return every capture it produced.
function record(...events) {
  let rec = startRecording();
  const captures = [];
  for (const event of events) {
    const step =
      event[0] === "+"
        ? recordDown(rec, event.slice(1))
        : recordUp(rec, event.slice(1));
    rec = step.rec;
    if (step.capture) captures.push(step.capture);
  }
  return captures;
}
const saved = (...events) =>
  record(...events)
    .filter((c) => c.kind === "accelerator")
    .map((c) => c.accelerator);

test("recording a modifier and a key yields the unchanged stored format", () => {
  assert.deepEqual(saved("+AltLeft", "+Space"), ["Alt+Space"]);
  assert.deepEqual(saved("+ControlLeft", "+ShiftLeft", "+MetaLeft", "+KeyK"), [
    "Control+Shift+Super+K",
  ]);
  assert.deepEqual(saved("+AltLeft", "+Digit7"), ["Alt+7"]);
  assert.deepEqual(saved("+ControlLeft", "+F12"), ["Control+F12"]);
  assert.deepEqual(saved("+AltLeft", "+ArrowLeft"), ["Alt+Left"]);
});

test("every MacBook key can follow a modifier, fn/Globe included", () => {
  for (const [code, stored] of [
    ["Backquote", "Backquote"],
    ["Minus", "Minus"],
    ["Equal", "Equal"],
    ["BracketLeft", "BracketLeft"],
    ["BracketRight", "BracketRight"],
    ["Backslash", "Backslash"],
    ["Semicolon", "Semicolon"],
    ["Quote", "Quote"],
    ["Comma", "Comma"],
    ["Period", "Period"],
    ["Slash", "Slash"],
    ["Escape", "Escape"],
    ["Backspace", "Backspace"],
    ["Delete", "Delete"],
    ["Home", "Home"],
    ["End", "End"],
    ["PageUp", "PageUp"],
    ["PageDown", "PageDown"],
    ["F13", "F13"],
    ["F20", "F20"],
    ["Numpad5", "Numpad5"],
    ["NumpadEnter", "NumpadEnter"],
    ["IntlBackslash", "IntlBackslash"],
  ])
    assert.deepEqual(saved("+AltLeft", `+${code}`), [`Alt+${stored}`], code);
  // fn/Globe arrives from the native shell as "Fn".
  assert.deepEqual(saved("+Fn", "+KeyJ"), ["Fn+J"]);
  assert.deepEqual(saved("+Fn", "+Space"), ["Fn+Space"]);
  // A right-hand modifier is recorded as that side.
  assert.deepEqual(saved("+MetaRight", "+KeyJ"), ["RightSuper+J"]);
});

test("any two modifiers alone, with sides, fn and Caps Lock", () => {
  // Released together: saved on the last key up, as before.
  assert.deepEqual(saved("+AltLeft", "+MetaLeft", "-MetaLeft", "-AltLeft"), [
    "Alt+Super",
  ]);
  assert.deepEqual(
    saved("+AltRight", "+MetaRight", "-AltRight", "-MetaRight"),
    ["RightAlt+RightSuper"],
  );
  assert.deepEqual(
    saved("+MetaLeft", "+MetaRight", "-MetaLeft", "-MetaRight"),
    ["LeftSuper+RightSuper"],
  );
  assert.deepEqual(saved("+Fn", "+ControlLeft", "-Fn", "-ControlLeft"), [
    "Fn+Control",
  ]);
  assert.deepEqual(
    saved("+CapsLock", "+ShiftLeft", "-ShiftLeft", "-CapsLock"),
    ["Shift+CapsLock"],
  );
  // The widest set held together wins even after keys come up one by one.
  assert.deepEqual(
    saved(
      "+AltLeft",
      "+MetaLeft",
      "+ShiftLeft",
      "-ShiftLeft",
      "-AltLeft",
      "-MetaLeft",
    ),
    ["Alt+Shift+Super"],
  );
  // One modifier alone is not a shortcut.
  assert.deepEqual(saved("+AltLeft", "-AltLeft"), []);
});

test("two ordinary keys pressed together", () => {
  assert.deepEqual(saved("+KeyJ", "+KeyK"), ["J+K"]);
  assert.deepEqual(saved("+Semicolon", "+Quote"), ["Semicolon+Quote"]);
  // A single bare key would fire while typing.
  const lone = record("+KeyJ", "-KeyJ");
  assert.ok(lone.every((c) => c.kind === "hint"));
  assert.deepEqual(saved("+KeyJ", "-KeyJ", "+KeyK", "-KeyK"), []);
});

test("Escape alone cancels; unknown keys hint, never save", () => {
  assert.deepEqual(record("+Escape"), [{ kind: "cancel" }]);
  assert.equal(record("+MediaPlayPause")[0].kind, "hint");
  assert.deepEqual(saved("+KeyA", "+Escape"), ["A+Escape"]);
});

test("recorded accelerators round-trip through the formatter", () => {
  const [stored] = saved("+AltLeft", "+ShiftLeft", "+Space");
  assert.equal(stored, "Alt+Shift+Space");
  assert.equal(formatShortcut(stored, "mac"), "⌥ ⇧ Space");
  let rec = recordDown(startRecording(), "MetaRight").rec;
  rec = recordDown(rec, "Fn").rec;
  assert.deepEqual(heldParts(rec, "mac"), ["fn", "Right ⌘"]);
});

test("new keys have keycaps, and the layout's labels override printable ones", () => {
  assert.equal(formatShortcut("Fn+J", "mac"), "fn J");
  assert.equal(formatShortcut("RightAlt+RightSuper", "mac"), "Right ⌥ Right ⌘");
  assert.equal(formatShortcut("LeftSuper+RightSuper", "mac"), "Left ⌘ Right ⌘");
  assert.equal(formatShortcut("Shift+CapsLock", "mac"), "⇧ ⇪");
  assert.equal(formatShortcut("Semicolon+Quote", "mac"), "; '");
  assert.equal(formatShortcut("Alt+Delete", "mac"), "⌥ ⌦");
  assert.equal(formatShortcut("Alt+PageUp", "mac"), "⌥ ⇞");
  setKeyLabels({ Semicolon: "Ö", Y: "Z" });
  try {
    assert.equal(formatShortcut("Alt+Semicolon", "mac"), "⌥ Ö");
    assert.equal(formatShortcut("Alt+Y", "mac"), "⌥ Z");
    assert.equal(formatShortcut("Alt+Space", "mac"), "⌥ Space");
  } finally {
    setKeyLabels({});
  }
});

// Hold-to-talk on a bare modifier chord (Option+Command) is stored as a string
// with no key; a single bare modifier would fire on every keystroke, so it is
// never a valid shortcut.
test("a modifier-only chord parses, displays and stores in canonical order", () => {
  assert.deepEqual(parseAccelerator("Super+Alt", "mac"), {
    mods: [
      { family: "alt", side: "any" },
      { family: "super", side: "any" },
    ],
    keys: [],
  });
  assert.equal(formatShortcut("Alt+Super", "mac"), "⌥ ⌘");
  assert.deepEqual(shortcutParts("Control+Alt", "windows"), ["Ctrl", "Alt"]);
});

test("a single bare key or modifier, or a repeated one, is not a shortcut", () => {
  assert.equal(parseAccelerator("Alt", "mac"), null);
  assert.equal(parseAccelerator("Alt+Alt", "mac"), null);
  assert.equal(parseAccelerator("J", "mac"), null);
  assert.equal(parseAccelerator("Fn", "mac"), null);
  assert.equal(parseAccelerator("J+K+L", "mac"), null);
  assert.equal(parseAccelerator("Alt+J+K", "mac"), null);
});

test("system clashes and caveats warn without refusing", () => {
  assert.match(shortcutWarnings("Super+Q", "mac")[0], /quits/);
  assert.match(shortcutWarnings("Super+Space", "mac")[0], /Spotlight/);
  assert.match(shortcutWarnings("Control+Space", "mac")[0], /input source/);
  // A right-hand ⌘ Q shadows the system's ⌘ Q for that key.
  assert.match(shortcutWarnings("RightSuper+Q", "mac")[0], /quits/);
  assert.match(shortcutWarnings("Fn+J", "mac").join(" "), /fn/);
  assert.match(
    shortcutWarnings("Shift+CapsLock", "mac").join(" "),
    /Caps Lock/,
  );
  assert.match(shortcutWarnings("J+K", "mac").join(" "), /50 ms/);
  // Common letter pairs get the rollover warning in either order; rare ones do not.
  assert.match(shortcutWarnings("T+H", "mac").join(" "), /often typed/);
  assert.match(shortcutWarnings("H+T", "mac").join(" "), /often typed/);
  assert.doesNotMatch(shortcutWarnings("J+K", "mac").join(" "), /often typed/);
  assert.deepEqual(shortcutWarnings("Control+Shift+Space", "mac"), []);
  // Warned shortcuts still parse: the user decides.
  assert.ok(parseAccelerator("Super+Q", "mac"));
});

test("overlap matches generic against side-specific keys", () => {
  assert.ok(overlaps("Alt+Space", "RightAlt+Space", "mac"));
  assert.ok(!overlaps("LeftAlt+Space", "RightAlt+Space", "mac"));
  assert.ok(overlaps("J+K", "K+J", "mac"));
});

// Keep in step with DEFAULT_*_SHORTCUT in crates/jargon-vault/src/preferences.rs.
test("the shipped default shortcuts round-trip through the formatter", () => {
  const defaults = {
    "Control+Shift+Space": ["⌃", "⇧", "Space"],
    "Control+Shift+P": ["⌃", "⇧", "P"],
    "Control+Shift+C": ["⌃", "⇧", "C"],
  };
  for (const [stored, parts] of Object.entries(defaults)) {
    assert.deepEqual(shortcutParts(stored, "mac"), parts);
    const parsed = parseAccelerator(stored, "mac");
    assert.ok(parsed);
    assert.equal(toAccelerator(parsed), stored);
  }
  assert.equal(
    formatShortcut("Control+Shift+Space", "windows"),
    "Ctrl+Shift+Space",
  );
});
