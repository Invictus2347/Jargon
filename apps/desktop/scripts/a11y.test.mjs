// Static accessibility guards for Jargon's own UI. These cannot replace a real
// VoiceOver pass; they stop the regressions that are cheap to detect: removed
// focus rings, unlabeled controls, motion that ignores Reduce Motion, and
// hand-rolled dialogs without focus handling.
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { loadTs } from "./load-ts.mjs";

const root = fileURLToPath(new URL("..", import.meta.url));
const src = join(root, "src");
const walk = (dir) =>
  readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (name === "generated") return [];
    return statSync(path).isDirectory() ? walk(path) : [path];
  });
const all = walk(src);
const rel = (file) => relative(root, file);
// The dev-only browser preview fakes the native bridge; it ships nowhere.
const shipped = (file) => !file.includes("/preview/");
const cssFiles = all.filter((f) => f.endsWith(".css") && shipped(f));
const tsxFiles = all.filter((f) => f.endsWith(".tsx") && shipped(f));
const read = (file) => readFileSync(file, "utf8");
const stripComments = (css) => css.replace(/\/\*[\s\S]*?\*\//g, "");

/** Innermost `selector { body }` blocks; @media wrappers are looked through. */
function rules(css) {
  const out = [];
  const re = /([^{}]+)\{([^{}]*)\}/g;
  for (let m; (m = re.exec(stripComments(css))); )
    out.push({ selector: m[1].trim(), body: m[2] });
  return out;
}

test("outline is only removed where focus is replaced or not keyboard-reachable", () => {
  // Each entry names why removing the outline is safe.
  const allowed = [
    /:focus:not\(:focus-visible\)$/, // pointer focus; keyboard focus keeps the ring
    /^h1:focus-visible$/, // heading focused by script after navigation
    /^\.fr-stage:focus-visible$/, // first-run stage focused by script
    /^\.fr-window-input(:focus-visible)?$/, // ring is drawn on the container
  ];
  const offenders = [];
  for (const file of cssFiles)
    for (const { selector, body } of rules(read(file)))
      if (/outline\s*:\s*(none|0)\b/.test(body))
        for (const one of selector.split(","))
          if (!allowed.some((re) => re.test(one.trim())))
            offenders.push(`${rel(file)}: ${one.trim()}`);
  assert.deepEqual(offenders, []);
});

test("every keyboard-focused element gets a solid outline token", () => {
  const styles = rules(read(join(src, "styles.css")));
  const generic = styles.find((r) => r.selector === ":focus-visible");
  assert.ok(generic, "global :focus-visible rule");
  assert.match(
    generic.body,
    /outline\s*:\s*\d+px solid var\(--focus-outline\)/,
  );
  const tokens = read(join(src, "tokens.css"));
  assert.match(tokens, /--focus-outline\s*:\s*#/);
  assert.match(
    tokens,
    /prefers-color-scheme: dark[\s\S]*--focus-outline\s*:\s*#/,
    "dark palette overrides the focus outline",
  );
  // The practice textarea hides its own outline; its container must show one.
  const window = rules(read(join(src, "FirstRun.css"))).find(
    (r) => r.selector === ".fr-practice-window:focus-within",
  );
  assert.match(window?.body ?? "", /outline\s*:\s*\d+px solid/);
});

test("focus outline colors keep 3:1 against the Forest surfaces", () => {
  const tokens = read(join(src, "tokens.css"));
  const hex = (name, scope) =>
    new RegExp(`${name}\\s*:\\s*(#[0-9a-fA-F]{6})`).exec(scope)?.[1];
  const luminance = (h) => {
    const [r, g, b] = [1, 3, 5]
      .map((i) => parseInt(h.slice(i, i + 2), 16) / 255)
      .map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  };
  const dark = tokens.indexOf("prefers-color-scheme: dark");
  const light = tokens.slice(0, dark);
  const night = tokens.slice(dark);
  for (const [scope, name] of [
    [light, "light"],
    [night, "dark"],
  ])
    for (const surface of ["--bg", "--surface", "--bg-sidebar"]) {
      const ring = hex("--focus-outline", scope);
      const fill = hex(`${surface}`, scope);
      assert.ok(ring && fill, `${name} ${surface}`);
      assert.ok(
        ratio(ring, fill) >= 3,
        `${name}: ${ring} on ${surface} ${fill} is ${ratio(ring, fill).toFixed(2)}`,
      );
    }
});

test("Reduce Motion: keyframe stylesheets and the global sheet opt out", () => {
  for (const file of cssFiles) {
    const css = read(file);
    if (/@keyframes/.test(css))
      assert.match(
        css,
        /prefers-reduced-motion\s*:\s*reduce/,
        `${rel(file)} defines @keyframes without a reduced-motion block`,
      );
  }
  // main.tsx imports styles.css app-wide, so its universal rule covers every
  // animation and transition that does not need a bespoke fallback.
  const reduced =
    /@media \(prefers-reduced-motion: reduce\)\s*\{([\s\S]*?)\n\}/.exec(
      read(join(src, "styles.css")),
    );
  assert.ok(reduced, "styles.css reduced-motion block");
  assert.match(reduced[1], /\*,[\s\S]*animation-duration:\s*1ms !important/);
  assert.match(reduced[1], /transition-duration:\s*1ms !important/);
  assert.match(reduced[1], /scroll-behavior:\s*auto !important/);
});

test("Reduce Motion: scripted smooth scrolling consults the preference", () => {
  for (const file of tsxFiles) {
    const text = read(file);
    if (/behavior:\s*["']smooth["']/.test(text))
      assert.match(text, /prefers-reduced-motion/, rel(file));
  }
});

test("Reduce Motion: JS-driven effects are gated by the motion policy", () => {
  const policy = read(join(src, "motion/useMotionPolicy.ts"));
  assert.match(policy, /prefers-reduced-motion: reduce/);
  for (const name of ["RecordingHalo", "ProcessingIndicator"])
    assert.match(
      read(join(src, `motion/${name}.tsx`)),
      /policy\.animate/,
      `${name} must render vendor motion only when policy.animate`,
    );
});

// --- JSX structure ---------------------------------------------------------
function jsxElements(file) {
  const sf = ts.createSourceFile(
    file,
    read(file),
    ts.ScriptTarget.Latest,
    true,
    ts.ScriptKind.TSX,
  );
  const found = [];
  const visit = (node) => {
    if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node)) {
      const opening = ts.isJsxElement(node) ? node.openingElement : node;
      const attrs = new Map();
      let spread = false;
      for (const a of opening.attributes.properties) {
        if (ts.isJsxAttribute(a)) attrs.set(a.name.text, a.initializer ?? true);
        else spread = true;
      }
      found.push({
        node,
        tag: opening.tagName.getText(),
        attrs,
        spread,
        line: sf.getLineAndCharacterOfPosition(node.getStart()).line + 1,
      });
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return found;
}
const text = (value) =>
  value && value !== true && ts.isStringLiteral(value) ? value.text : undefined;
const hasName = (el) =>
  el.spread || el.attrs.has("aria-label") || el.attrs.has("aria-labelledby");
/** Does visible, non-icon content exist inside this element? */
function hasContent(node) {
  if (!ts.isJsxElement(node)) return false;
  return node.children.some((child) => {
    if (ts.isJsxText(child)) return child.getText().trim().length > 0;
    if (ts.isJsxExpression(child)) return !!child.expression;
    if (ts.isJsxElement(child))
      return child.openingElement.tagName.getText() !== "Icon"
        ? hasContent(child) ||
            child.openingElement.tagName.getText() === "Fragment"
        : false;
    return false;
  });
}

test("icon-only buttons have an accessible name", () => {
  const bad = [];
  for (const file of tsxFiles)
    for (const el of jsxElements(file))
      if (el.tag === "button" && !hasName(el) && !hasContent(el.node))
        bad.push(`${rel(file)}:${el.line}`);
  assert.deepEqual(bad, []);
});

test("form controls are labeled", () => {
  const bad = [];
  for (const file of tsxFiles) {
    const elements = jsxElements(file);
    const labelFor = new Set(
      elements
        .filter((e) => e.tag === "label" && e.attrs.has("htmlFor"))
        .map((e) => text(e.attrs.get("htmlFor")) ?? "*dynamic*"),
    );
    for (const el of elements) {
      if (!["input", "select", "textarea"].includes(el.tag)) continue;
      if (text(el.attrs.get("type")) === "hidden" || hasName(el)) continue;
      let wrapped = false;
      for (let p = el.node.parent; p; p = p.parent)
        if (
          ts.isJsxElement(p) &&
          p.openingElement.tagName.getText() === "label"
        )
          wrapped = true;
      const id = text(el.attrs.get("id"));
      const dynamicId = el.attrs.has("id") && id === undefined;
      if (wrapped || (id && labelFor.has(id)) || (dynamicId && labelFor.size))
        continue;
      bad.push(`${rel(file)}:${el.line}`);
    }
  }
  assert.deepEqual(bad, []);
});

test("images are described or decorative", () => {
  const bad = [];
  for (const file of tsxFiles)
    for (const el of jsxElements(file))
      if (el.tag === "img" && !el.attrs.has("alt") && !el.spread)
        bad.push(`${rel(file)}:${el.line}`);
  assert.deepEqual(bad, []);
});

test("buttons keep button semantics and clicks live on real controls", () => {
  const bad = [];
  const mouseOnly = new Set(["fr-sheet-scrim"]); // Escape also closes the sheet
  for (const file of tsxFiles)
    for (const el of jsxElements(file)) {
      const role = text(el.attrs.get("role"));
      if (
        el.tag === "button" &&
        ["listitem", "list", "presentation", "none"].includes(role)
      )
        bad.push(`${rel(file)}:${el.line} button role=${role}`);
      if (
        ["div", "span", "li", "p", "section"].includes(el.tag) &&
        el.attrs.has("onClick")
      ) {
        const cls = text(el.attrs.get("className"));
        if (!mouseOnly.has(cls) && !role)
          bad.push(`${rel(file)}:${el.line} ${el.tag} onClick without role`);
      }
    }
  assert.deepEqual(bad, []);
});

test("modal dialogs use ModalDialog (focus in, trap, Escape, restore)", () => {
  for (const file of tsxFiles) {
    if (file.endsWith("/ModalDialog.tsx")) continue;
    const dialogs = jsxElements(file).filter(
      (e) =>
        text(e.attrs.get("role")) === "dialog" || e.attrs.has("aria-modal"),
    );
    assert.equal(dialogs.length, 0, `${rel(file)} hand-rolls a dialog`);
  }
  const modal = read(join(src, "ModalDialog.tsx"));
  assert.match(modal, /key === "Escape"/);
  assert.match(modal, /key !== "Tab"/);
  assert.match(modal, /opener[\s\S]*\.focus\(\)/);
});

test("segmented controls expose radio semantics with arrow-key navigation", () => {
  const segmented = read(join(src, "Segmented.tsx"));
  assert.match(segmented, /role="radiogroup"/);
  assert.match(segmented, /role="radio"/);
  assert.match(segmented, /aria-checked/);
  for (const key of [
    "ArrowRight",
    "ArrowLeft",
    "ArrowUp",
    "ArrowDown",
    "Home",
    "End",
  ])
    assert.match(segmented, new RegExp(key));
});

test("navigation marks the current page", () => {
  const app = read(join(src, "App.tsx"));
  assert.match(app, /<nav aria-label="Settings">/);
  assert.equal(
    (app.match(/aria-current=\{page === /g) ?? []).length >= 2,
    true,
  );
});

// --- Spoken shortcuts --------------------------------------------------------
test("shortcuts are spoken in words, not glyphs", () => {
  const { spokenShortcut, spokenHeld, recordDown, startRecording } =
    loadTs("shortcut.ts");
  assert.equal(
    spokenShortcut("Control+Shift+Space", "mac"),
    "Control Shift Space",
  );
  assert.equal(spokenShortcut("Alt+Space", "mac"), "Option Space");
  assert.equal(spokenShortcut("Super+Alt+K", "mac"), "Option Command K");
  assert.equal(spokenShortcut("Alt+Super", "mac"), "Option Command");
  assert.equal(spokenShortcut("Alt+Space", "windows"), "Alt Space");
  assert.equal(spokenShortcut("Control+Up", "linux"), "Control Up Arrow");
  let rec = recordDown(startRecording(), "ControlLeft").rec;
  rec = recordDown(rec, "ShiftLeft").rec;
  assert.equal(spokenHeld(rec, "mac"), "Control Shift");
  // Sides, fn and the new keys are spelled out too.
  assert.equal(
    spokenShortcut("RightAlt+RightSuper", "mac"),
    "Right Option Right Command",
  );
  assert.equal(spokenShortcut("Fn+Semicolon", "mac"), "Function Semicolon");
  assert.equal(spokenShortcut("J+K", "mac"), "J K");
  assert.equal(spokenShortcut("Alt+Delete", "mac"), "Option Forward Delete");
  assert.doesNotMatch(
    spokenShortcut("Control+Alt+Shift+Super+A", "mac"),
    /[⌃⌥⇧⌘]/,
  );
});

test("the shortcut recorder announces its state and labels the field in words", () => {
  const recorder = read(join(src, "ShortcutRecorder.tsx"));
  assert.match(recorder, /spokenShortcut\(/);
  assert.match(
    recorder,
    /role="status"[^>]*aria-live="polite"|aria-live="polite"[^>]*role="status"/,
  );
  assert.match(recorder, /aria-label=\{[\s\S]*?spokenShortcut/);
  // Glyph keycaps are decoration beside the spoken label.
  assert.match(recorder, /className="keycaps"\s+aria-hidden="true"/);
});

// --- Native pill -------------------------------------------------------------
test("native recording pill labels itself, announces states and honors Reduce Motion", () => {
  const shell = read(join(root, "src-tauri/native/shell.m"));
  assert.match(shell, /pillSurface\.accessibilityLabel\s*=/);
  assert.match(shell, /NSAccessibilityAnnouncementRequestedNotification/);
  assert.match(shell, /accessibilityDisplayShouldReduceMotion/);
  // Every NSAnimationContext/CA animation path is gated on reduce_motion().
  assert.match(shell, /!reduce_motion\(\)/);
});
