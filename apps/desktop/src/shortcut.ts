// One formatter for every displayed shortcut, and the recorder's key logic.
// The stored accelerator ("Control+Shift+Space", "RightAlt+RightSuper",
// "Fn+J", "J+K") names physical keys and never changes shape; only its display
// is platform- and layout-aware. Mirrors src-tauri/src/keys.rs, which owns
// matching. Keep syntax erasable: node --test imports this.
type Platform = "mac" | "windows" | "linux";
type Family = "fn" | "control" | "alt" | "shift" | "super" | "caps";
/** Which physical key(s) of a modifier family: either side, one side, or both. */
type Side = "any" | "left" | "right" | "both";

interface Accelerator {
  mods: { family: Family; side: Side }[];
  /** Stored key names in recorded order: one with modifiers, two alone, none for a modifier chord. */
  keys: string[];
}

// Canonical order, also the stored order: Fn+Control+Alt+Shift+Super+CapsLock+keys.
const ORDER: Family[] = ["fn", "control", "alt", "shift", "super", "caps"];
const STORED: Record<Family, string> = {
  fn: "Fn",
  control: "Control",
  alt: "Alt",
  shift: "Shift",
  super: "Super",
  caps: "CapsLock",
};
const FAMILY_ALIASES: Record<string, Family | "cmdorctrl"> = {
  control: "control",
  ctrl: "control",
  alt: "alt",
  option: "alt",
  opt: "alt",
  shift: "shift",
  super: "super",
  command: "super",
  cmd: "super",
  meta: "super",
  win: "super",
  os: "super",
  commandorcontrol: "cmdorctrl",
  commandorctrl: "cmdorctrl",
  cmdorcontrol: "cmdorctrl",
  cmdorctrl: "cmdorctrl",
  fn: "fn",
  globe: "fn",
  function: "fn",
  capslock: "caps",
  caps: "caps",
};
const SIDED: Family[] = ["control", "alt", "shift", "super"];

const MAC_MOD: Record<Family, string> = {
  fn: "fn",
  control: "⌃",
  alt: "⌥",
  shift: "⇧",
  super: "⌘",
  caps: "⇪",
};
const WORD_MOD: Record<Exclude<Platform, "mac">, Record<Family, string>> = {
  windows: {
    fn: "Fn",
    control: "Ctrl",
    alt: "Alt",
    shift: "Shift",
    super: "Win",
    caps: "Caps Lock",
  },
  linux: {
    fn: "Fn",
    control: "Ctrl",
    alt: "Alt",
    shift: "Shift",
    super: "Super",
    caps: "Caps Lock",
  },
};

interface KeyDef {
  name: string;
  /** KeyboardEvent.code of the physical key. */
  code: string;
  mac: string;
  spoken: string;
  /** What it types depends on the layout, so the keycap follows the layout. */
  printable: boolean;
}
const key = (
  name: string,
  code: string,
  mac: string,
  spoken: string,
  printable = false,
): KeyDef => ({ name, code, mac, spoken, printable });
const KEYS: KeyDef[] = [
  ..."ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    .split("")
    .map((l) => key(l, `Key${l}`, l, l, true)),
  ..."0123456789".split("").map((d) => key(d, `Digit${d}`, d, d, true)),
  key("Backquote", "Backquote", "`", "Backquote", true),
  key("Minus", "Minus", "-", "Minus", true),
  key("Equal", "Equal", "=", "Equals", true),
  key("BracketLeft", "BracketLeft", "[", "Left Bracket", true),
  key("BracketRight", "BracketRight", "]", "Right Bracket", true),
  key("Backslash", "Backslash", "\\", "Backslash", true),
  key("Semicolon", "Semicolon", ";", "Semicolon", true),
  key("Quote", "Quote", "'", "Quote", true),
  key("Comma", "Comma", ",", "Comma", true),
  key("Period", "Period", ".", "Period", true),
  key("Slash", "Slash", "/", "Slash", true),
  key("IntlBackslash", "IntlBackslash", "§", "Section", true),
  key("IntlYen", "IntlYen", "¥", "Yen", true),
  key("IntlRo", "IntlRo", "_", "Ro", true),
  key("Lang1", "Lang1", "かな", "Kana"),
  key("Lang2", "Lang2", "英数", "Eisu"),
  key("Space", "Space", "Space", "Space"),
  key("Tab", "Tab", "⇥", "Tab"),
  key("Enter", "Enter", "↩", "Return"),
  key("Escape", "Escape", "⎋", "Escape"),
  key("Backspace", "Backspace", "⌫", "Delete"),
  key("Delete", "Delete", "⌦", "Forward Delete"),
  key("Home", "Home", "↖", "Home"),
  key("End", "End", "↘", "End"),
  key("PageUp", "PageUp", "⇞", "Page Up"),
  key("PageDown", "PageDown", "⇟", "Page Down"),
  key("Up", "ArrowUp", "↑", "Up Arrow"),
  key("Down", "ArrowDown", "↓", "Down Arrow"),
  key("Left", "ArrowLeft", "←", "Left Arrow"),
  key("Right", "ArrowRight", "→", "Right Arrow"),
  key("Insert", "Insert", "Help", "Help"),
  ...Array.from({ length: 20 }, (_, i) =>
    key(`F${i + 1}`, `F${i + 1}`, `F${i + 1}`, `F${i + 1}`),
  ),
  ..."0123456789"
    .split("")
    .map((d) => key(`Numpad${d}`, `Numpad${d}`, `Num ${d}`, `Keypad ${d}`)),
  key("NumpadDecimal", "NumpadDecimal", "Num .", "Keypad Decimal"),
  key("NumpadMultiply", "NumpadMultiply", "Num *", "Keypad Multiply"),
  key("NumpadAdd", "NumpadAdd", "Num +", "Keypad Plus"),
  key("NumpadSubtract", "NumpadSubtract", "Num -", "Keypad Minus"),
  key("NumpadDivide", "NumpadDivide", "Num /", "Keypad Divide"),
  key("NumpadEqual", "NumpadEqual", "Num =", "Keypad Equals"),
  key("NumpadEnter", "NumpadEnter", "⌤", "Keypad Enter"),
  key("NumLock", "NumLock", "⌧", "Clear"),
];
const BY_NAME = new Map(KEYS.map((k) => [k.name.toLowerCase(), k]));
const BY_CODE = new Map(KEYS.map((k) => [k.code, k]));
const KEY_ALIASES: Record<string, string> = {
  "`": "backquote",
  "-": "minus",
  "=": "equal",
  "[": "bracketleft",
  "]": "bracketright",
  "\\": "backslash",
  ";": "semicolon",
  "'": "quote",
  ",": "comma",
  ".": "period",
  "/": "slash",
  arrowup: "up",
  arrowdown: "down",
  arrowleft: "left",
  arrowright: "right",
  return: "enter",
  esc: "escape",
  forwarddelete: "delete",
  help: "insert",
  numpadclear: "numlock",
  clear: "numlock",
  numpadplus: "numpadadd",
  numplus: "numpadadd",
  numadd: "numpadadd",
};

function keyByName(token: string): KeyDef | undefined {
  let lower = token.toLowerCase();
  lower = KEY_ALIASES[lower] ?? lower;
  const letter = /^key([a-z])$/.exec(lower);
  const digit = /^digit([0-9])$/.exec(lower);
  if (letter) lower = letter[1];
  else if (digit) lower = digit[1];
  else if (/^num(?!pad|lock)./.test(lower)) lower = `numpad${lower.slice(3)}`;
  return BY_NAME.get(lower);
}

/** Layout keycaps from the native shell, by stored key name ("Semicolon" -> "Ö"). */
let layoutLabels: Record<string, string> = {};
export function setKeyLabels(labels: Record<string, string> | undefined) {
  layoutLabels = labels ?? {};
}

export function detectPlatform(
  source:
    | { platform?: string; userAgent?: string }
    | undefined = typeof navigator === "undefined" ? undefined : navigator,
): Platform {
  const text = `${source?.platform ?? ""} ${source?.userAgent ?? ""}`;
  if (/Mac|iPhone|iPad/i.test(text)) return "mac";
  if (/Win/i.test(text)) return "windows";
  return "linux";
}

function modifierToken(
  token: string,
  platform: Platform,
): { family: Family; side: Exclude<Side, "both" | "any"> | "any" } | null {
  const lower = token.toLowerCase();
  let side: "any" | "left" | "right" = "any";
  let base = lower;
  for (const [prefix, which] of [
    ["left", "left"],
    ["right", "right"],
  ] as const) {
    if (lower.startsWith(prefix)) {
      side = which;
      base = lower.slice(prefix.length);
    } else if (lower.endsWith(prefix)) {
      side = which;
      base = lower.slice(0, -prefix.length);
    }
  }
  const alias = FAMILY_ALIASES[base];
  if (!alias) return null;
  if (alias === "cmdorctrl")
    return side === "any"
      ? { family: platform === "mac" ? "super" : "control", side }
      : null;
  if ((alias === "fn" || alias === "caps") && side !== "any") return null;
  return { family: alias, side };
}

/**
 * Parse a stored accelerator. Two ordinary keys at most, never combined with
 * modifiers; a single key or a single modifier is not a shortcut (it would
 * fire while typing). CommandOrControl resolves per platform.
 */
export function parseAccelerator(
  value: string,
  platform: Platform = detectPlatform(),
): Accelerator | null {
  if (!value.trim() || value.endsWith("+")) return null;
  const named = new Map<Family, Set<string>>();
  const keys: string[] = [];
  for (const raw of value.split("+")) {
    const token = raw.trim();
    if (!token) return null;
    const mod = modifierToken(token, platform);
    if (mod) {
      const sides = named.get(mod.family) ?? new Set<string>();
      sides.add(mod.side);
      named.set(mod.family, sides);
      continue;
    }
    const def = keyByName(token);
    if (!def) return null;
    if (!keys.includes(def.name)) keys.push(def.name);
  }
  const mods: Accelerator["mods"] = [];
  let count = 0;
  for (const family of ORDER) {
    const sides = named.get(family);
    if (!sides) continue;
    const side: Side =
      sides.has("left") && sides.has("right")
        ? "both"
        : sides.has("left")
          ? "left"
          : sides.has("right")
            ? "right"
            : "any";
    mods.push({ family, side });
    count += side === "both" ? 2 : 1;
  }
  const valid =
    keys.length === 0
      ? count >= 2
      : keys.length === 1
        ? count >= 1
        : keys.length === 2 && count === 0;
  return valid ? { mods, keys } : null;
}

function keyLabel(name: string, platform: Platform): string {
  const def = BY_NAME.get(name.toLowerCase());
  if (!def) return name;
  if (def.printable && layoutLabels[def.name]) return layoutLabels[def.name];
  if (platform === "mac" || def.printable) return def.mac;
  return def.name;
}

function modLabels(
  mod: { family: Family; side: Side },
  platform: Platform,
): string[] {
  const name =
    platform === "mac" ? MAC_MOD[mod.family] : WORD_MOD[platform][mod.family];
  switch (mod.side) {
    case "left":
      return [`Left ${name}`];
    case "right":
      return [`Right ${name}`];
    case "both":
      return [`Left ${name}`, `Right ${name}`];
    default:
      return [name];
  }
}

/** Keycap labels, one per physical key: ["⌥", "Space"], ["Right ⌘", "J"]. */
export function shortcutParts(
  value: string,
  platform: Platform = detectPlatform(),
): string[] {
  const parsed = parseAccelerator(value, platform);
  if (!parsed) return value ? [value] : [];
  return [
    ...parsed.mods.flatMap((m) => modLabels(m, platform)),
    ...parsed.keys.map((k) => keyLabel(k, platform)),
  ];
}

/** Plain-text form: "⌥ Space" on a Mac, "Alt+Space" elsewhere. */
export function formatShortcut(
  value: string,
  platform: Platform = detectPlatform(),
): string {
  return shortcutParts(value, platform).join(platform === "mac" ? " " : "+");
}

export function toAccelerator(accelerator: Accelerator): string {
  return [
    ...accelerator.mods.flatMap(({ family, side }) => {
      const name = STORED[family];
      if (side === "left") return [`Left${name}`];
      if (side === "right") return [`Right${name}`];
      if (side === "both") return [`Left${name}`, `Right${name}`];
      return [name];
    }),
    ...accelerator.keys,
  ].join("+");
}

/** Some held state would satisfy both shortcuts, so one press fires both. */
export function overlaps(
  a: string,
  b: string,
  platform: Platform = detectPlatform(),
): boolean {
  const x = parseAccelerator(a, platform);
  const y = parseAccelerator(b, platform);
  if (!x || !y) return false;
  const sortedKeys = (p: Accelerator) => [...p.keys].sort().join("+");
  if (sortedKeys(x) !== sortedKeys(y)) return false;
  const accepts = (side: Side | undefined, held: string) =>
    side === undefined
      ? held === "none"
      : side === "any"
        ? held !== "none"
        : side === held;
  return ORDER.every((family) => {
    const sx = x.mods.find((m) => m.family === family)?.side;
    const sy = y.mods.find((m) => m.family === family)?.side;
    return ["none", "left", "right", "both"].some(
      (held) => accepts(sx, held) && accepts(sy, held),
    );
  });
}

// ---------------------------------------------------------------------------
// Recording. Every physical key is captured by KeyboardEvent.code; fn/Globe
// and Caps Lock come from the native shell (the WebView does not report them
// as held keys), as codes "Fn" and "CapsLock".

/** Modifier keys by KeyboardEvent.code: family and which side. */
const MODIFIER_CODES: Record<
  string,
  { family: Family; side: "left" | "right" }
> = {
  ControlLeft: { family: "control", side: "left" },
  ControlRight: { family: "control", side: "right" },
  AltLeft: { family: "alt", side: "left" },
  AltRight: { family: "alt", side: "right" },
  ShiftLeft: { family: "shift", side: "left" },
  ShiftRight: { family: "shift", side: "right" },
  MetaLeft: { family: "super", side: "left" },
  MetaRight: { family: "super", side: "right" },
  OSLeft: { family: "super", side: "left" },
  OSRight: { family: "super", side: "right" },
  Fn: { family: "fn", side: "left" },
  CapsLock: { family: "caps", side: "left" },
};
/** Codes the native shell reports; the WebView's own events for them are ignored. */
export const NATIVE_CODES = ["Fn", "CapsLock"];

export interface Recording {
  /** Modifier key codes held now, in press order. */
  mods: string[];
  /** Ordinary key names held now, in press order. */
  keys: string[];
  /** The widest set of modifier keys held together since all were released. */
  peak: string[];
  /** An ordinary key went down during this hold, so it is no modifier chord. */
  typed: boolean;
}
export const startRecording = (): Recording => ({
  mods: [],
  keys: [],
  peak: [],
  typed: false,
});

export type Capture =
  | { kind: "accelerator"; accelerator: string }
  | { kind: "cancel" }
  | { kind: "hint"; message: string }
  | null;

/**
 * Stored modifiers for a set of held modifier keys. A left-hand modifier is
 * recorded as the generic one (it has always matched either side, and keeps
 * working without Accessibility); a right-hand one is recorded as that side,
 * so Right ⌘ + Right ⌥ leaves the left keys free; both sides are recorded as both.
 */
function modsOf(codes: string[]): Accelerator["mods"] {
  return ORDER.flatMap((family) => {
    const sides = codes
      .map((code) => MODIFIER_CODES[code])
      .filter((m) => m?.family === family)
      .map((m) => m.side);
    if (sides.length === 0) return [];
    const left = sides.includes("left");
    const right = sides.includes("right");
    const side: Side =
      left && right && SIDED.includes(family)
        ? "both"
        : right && SIDED.includes(family)
          ? "right"
          : "any";
    return [{ family, side }];
  });
}

/** Keydown while recording (repeats already filtered out). */
export function recordDown(
  rec: Recording,
  code: string,
): { rec: Recording; capture: Capture } {
  if (MODIFIER_CODES[code]) {
    const mods = rec.mods.includes(code) ? rec.mods : [...rec.mods, code];
    const peak = mods.length > rec.peak.length ? mods : rec.peak;
    return { rec: { ...rec, mods, peak }, capture: null };
  }
  if (code === "Escape" && rec.mods.length === 0 && rec.keys.length === 0)
    return { rec, capture: { kind: "cancel" } };
  const def = BY_CODE.get(code);
  const typed = { ...rec, typed: true };
  if (!def)
    return {
      rec: typed,
      capture: {
        kind: "hint",
        message: "That key can’t be part of a shortcut",
      },
    };
  if (rec.mods.length > 0)
    return {
      rec: typed,
      capture: {
        kind: "accelerator",
        accelerator: toAccelerator({
          mods: modsOf(rec.mods),
          keys: [def.name],
        }),
      },
    };
  const others = rec.keys.filter((k) => k !== def.name);
  if (others.length === 1)
    return {
      rec: typed,
      capture: {
        kind: "accelerator",
        accelerator: toAccelerator({ mods: [], keys: [others[0], def.name] }),
      },
    };
  return {
    rec: { ...typed, keys: [...others, def.name] },
    capture: {
      kind: "hint",
      message: "Hold a modifier, or press a second key with it",
    },
  };
}

/**
 * Keyup while recording: once every key is released, the widest set of
 * modifier keys held together becomes a modifier-only chord, provided it has
 * two keys and no ordinary key was pressed meanwhile.
 */
export function recordUp(
  rec: Recording,
  code: string,
): { rec: Recording; capture: Capture } {
  const next = {
    ...rec,
    mods: rec.mods.filter((c) => c !== code),
    keys: rec.keys.filter((k) => k !== BY_CODE.get(code)?.name),
  };
  if (next.mods.length > 0 || next.keys.length > 0)
    return { rec: next, capture: null };
  const chord = !rec.typed && next.peak.length >= 2;
  const lone = !rec.typed && next.peak.length === 1;
  return {
    rec: startRecording(),
    capture: chord
      ? {
          kind: "accelerator",
          accelerator: toAccelerator({ mods: modsOf(next.peak), keys: [] }),
        }
      : lone
        ? { kind: "hint", message: "Add a key, or a second modifier" }
        : null,
  };
}

/** Keycaps for what is held right now while recording. */
export function heldParts(
  rec: Recording,
  platform: Platform = detectPlatform(),
): string[] {
  return [
    ...modsOf(rec.mods).flatMap((m) => modLabels(m, platform)),
    ...rec.keys.map((k) => keyLabel(k, platform)),
  ];
}

// Screen readers read glyphs such as "⌃ ⇧ Space" inconsistently (or skip them),
// so every announced shortcut is spelled in words: "Control Shift Space".
const SPOKEN_MOD: Record<Platform, Record<Family, string>> = {
  mac: {
    fn: "Function",
    control: "Control",
    alt: "Option",
    shift: "Shift",
    super: "Command",
    caps: "Caps Lock",
  },
  windows: {
    fn: "Function",
    control: "Control",
    alt: "Alt",
    shift: "Shift",
    super: "Windows",
    caps: "Caps Lock",
  },
  linux: {
    fn: "Function",
    control: "Control",
    alt: "Alt",
    shift: "Shift",
    super: "Super",
    caps: "Caps Lock",
  },
};

function spokenParts(accelerator: Accelerator, platform: Platform): string[] {
  const words = accelerator.mods.flatMap(({ family, side }) => {
    const name = SPOKEN_MOD[platform][family];
    if (side === "left") return [`Left ${name}`];
    if (side === "right") return [`Right ${name}`];
    if (side === "both") return [`Left ${name}`, `Right ${name}`];
    return [name];
  });
  for (const k of accelerator.keys) {
    const def = BY_NAME.get(k.toLowerCase());
    words.push(
      def?.printable && layoutLabels[def.name]
        ? layoutLabels[def.name]
        : (def?.spoken ?? k),
    );
  }
  return words;
}

/** What is held while recording, in words. */
export function spokenHeld(
  rec: Recording,
  platform: Platform = detectPlatform(),
): string {
  return spokenParts({ mods: modsOf(rec.mods), keys: rec.keys }, platform).join(
    " ",
  );
}

/** A stored accelerator in words: "Control Shift Space" or "Right Option Right Command". */
export function spokenShortcut(
  value: string,
  platform: Platform = detectPlatform(),
): string {
  const parsed = parseAccelerator(value, platform);
  return parsed ? spokenParts(parsed, platform).join(" ") : value;
}

// ---------------------------------------------------------------------------
// System clashes are warned about, never refused: the user decides.
const CLASHES: [string, string][] = [
  ["Super+Q", "quits the frontmost app"],
  ["Super+W", "closes the window"],
  ["Super+H", "hides the app"],
  ["Super+M", "minimises the window"],
  ["Super+Tab", "switches apps"],
  ["Super+Backquote", "switches windows"],
  ["Super+Space", "opens Spotlight"],
  ["Super+Comma", "opens an app’s settings"],
  ["Control+Space", "switches input source"],
  ["Control+Alt+Space", "switches input source"],
  ["Control+Super+Space", "opens Emoji & Symbols"],
  ["Control+Super+Q", "locks the screen"],
  ["Control+Super+F", "toggles full screen"],
  ["Alt+Super+Escape", "opens Force Quit"],
  ["Alt+Super+D", "shows or hides the Dock"],
  ["Shift+Super+3", "takes a screenshot"],
  ["Shift+Super+4", "takes a screenshot"],
  ["Shift+Super+5", "opens Screenshot"],
  ["Control+Up", "opens Mission Control"],
  ["Control+Down", "shows the app’s windows"],
  ["Control+Left", "switches Spaces"],
  ["Control+Right", "switches Spaces"],
  ...["C", "V", "X", "Z", "A", "S", "F", "N", "O", "P", "T"].map(
    (k): [string, string] => [`Super+${k}`, "is a standard app command"],
  ),
];

/** English letter pairs typed back to back often enough to roll over. */
const COMMON_PAIRS = new Set(
  (
    "th he in er an re on at en nd ti es or te of ed is it al ar st to nt ng " +
    "se ha as ou io le ve co me de hi ri ro ic ne ea ra ce li ch ll be ma si " +
    "om ur"
  ).split(" "),
);

/** Known clashes and caveats for a shortcut, in plain words. */
export function shortcutWarnings(
  value: string | null,
  platform: Platform = detectPlatform(),
): string[] {
  if (!value || platform !== "mac") return [];
  const parsed = parseAccelerator(value, platform);
  if (!parsed) return [];
  const warnings: string[] = [];
  for (const [clash, what] of CLASHES) {
    if (overlaps(value, clash, platform)) {
      warnings.push(
        `macOS uses ${formatShortcut(clash, platform)} for this: it ${what}. Jargon will take the keys while it runs.`,
      );
      break;
    }
  }
  if (parsed.mods.some((m) => m.family === "fn"))
    warnings.push(
      "fn (🌐) on its own may also show emoji, start dictation or switch input source (System Settings › Keyboard), and fn changes some keys, such as fn ← to Home.",
    );
  if (parsed.mods.some((m) => m.family === "caps"))
    warnings.push("Caps Lock still switches capitals on and off.");
  if (parsed.keys.length === 2) {
    warnings.push(
      "Pressing these two keys within 50 ms of each other starts the shortcut instead of typing them.",
    );
    const pair = parsed.keys.join("").toLowerCase();
    if (
      pair.length === 2 &&
      (COMMON_PAIRS.has(pair) || COMMON_PAIRS.has(pair[1] + pair[0]))
    )
      warnings.push(
        `${parsed.keys.join(" and ")} are often typed one right after the other, so fast typing may start it by mistake. If you keep typing, Jargon cancels it and types the keys.`,
      );
  }
  return warnings;
}
