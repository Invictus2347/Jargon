// Generates docs/vocabulary.md, the user-facing glossary, from the cue
// vocabulary packs in crates/jargon-compose/vocabulary/*.json.
//
//   node scripts/vocabulary-doc.mjs [vocabularyDir] [--out file] [--check]

import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
export const DEFAULT_VOCABULARY_DIR = resolve(
  here,
  "../crates/jargon-compose/vocabulary",
);
export const DEFAULT_OUTPUT = resolve(here, "../../../docs/vocabulary.md");

// Pack file stem, in the order the glossary lists them, with display name.
export const PACKS = [
  ["interface", "Interface"],
  ["motion", "Motion"],
  ["software", "Software"],
  ["systems", "Systems & backend"],
  ["security", "Security"],
  ["ops", "DevOps & SRE"],
  ["product", "Product"],
  ["data", "Data & analytics"],
  ["agents", "Agents & prompting"],
  ["game", "Game development"],
  ["social", "Social media"],
  ["visual", "AI image & video"],
  ["marketing", "Marketing"],
  ["writing", "Writing"],
];

const README_PATH = "apps/desktop/crates/jargon-compose/vocabulary/README.md";

function titleCase(stem) {
  return stem
    .split(/[-_\s]+/)
    .filter(Boolean)
    .map((w) => w[0].toUpperCase() + w.slice(1))
    .join(" ");
}

function cell(text) {
  return String(text ?? "")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/\\/g, "\\\\")
    .replace(/\|/g, "\\|");
}

// GitHub-style heading anchor.
function anchor(title) {
  return title
    .toLowerCase()
    .replace(/[^a-z0-9 _-]/g, "")
    .replace(/ /g, "-");
}

function byTerm(a, b) {
  const x = a.term.toLowerCase();
  const y = b.term.toLowerCase();
  if (x < y) return -1;
  if (x > y) return 1;
  return a.term < b.term ? -1 : a.term > b.term ? 1 : 0;
}

function loadPacks(dir) {
  const stems = new Set(
    readdirSync(dir)
      .filter((f) => f.endsWith(".json"))
      .map((f) => f.slice(0, -".json".length)),
  );
  const known = PACKS.filter(([stem]) => stems.has(stem));
  const extra = [...stems]
    .filter((s) => !PACKS.some(([stem]) => stem === s))
    .sort()
    .map((s) => [s, titleCase(s)]);
  return [...known, ...extra].map(([stem, name]) => {
    const file = `${stem}.json`;
    const cues = JSON.parse(readFileSync(join(dir, file), "utf8"));
    if (!Array.isArray(cues)) {
      throw new Error(`${file}: expected an array of cues`);
    }
    for (const cue of cues) {
      if (typeof cue?.term !== "string" || typeof cue?.means !== "string") {
        throw new Error(`${file}: every cue needs a "term" and "means"`);
      }
    }
    return { name, cues: [...cues].sort(byTerm) };
  });
}

export function generate(dir = DEFAULT_VOCABULARY_DIR) {
  const packs = loadPacks(dir);
  const out = [];
  out.push("# Jargon vocabulary", "");
  out.push(
    "When you describe something in plain words, Jargon's Prompt mode names it by its term of art, so the request you hand to a model uses the vocabulary a practitioner would. " +
      "It only names what you described: it never adds anything you didn't ask for. " +
      "This page lists every term Jargon recognises, grouped by field.",
    "",
  );
  out.push("## Contents", "");
  for (const { name, cues } of packs) {
    const n = cues.length;
    out.push(
      `- [${name}](#${anchor(name)}) (${n} ${n === 1 ? "term" : "terms"})`,
    );
  }
  out.push("");
  for (const { name, cues } of packs) {
    out.push(`## ${name}`, "");
    if (cues.length === 0) {
      out.push("No terms yet.", "");
      continue;
    }
    out.push("| You might say | Term | Meaning |", "| --- | --- | --- |");
    for (const cue of cues) {
      const say = Array.isArray(cue.examples) ? cue.examples[0] : "";
      out.push(`| ${cell(say)} | ${cell(cue.term)} | ${cell(cue.means)} |`);
    }
    out.push("");
  }
  out.push("## Add a term", "");
  out.push(
    `Terms live in one JSON file per field. See [${README_PATH}](../${README_PATH}) for the format, then run \`bun run vocabulary:doc\` in \`apps/desktop\` to regenerate this page.`,
    "",
  );
  return out.join("\n");
}

function main(argv) {
  let dir = DEFAULT_VOCABULARY_DIR;
  let outPath = DEFAULT_OUTPUT;
  let check = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--check") check = true;
    else if (a === "--out") outPath = resolve(argv[++i]);
    else dir = resolve(a);
  }
  const next = generate(dir);
  if (check) {
    const current = existsSync(outPath) ? readFileSync(outPath, "utf8") : null;
    if (current !== next) {
      console.error(
        `${outPath} is out of date. Run \`bun run vocabulary:doc\` in apps/desktop and commit the result.`,
      );
      process.exit(1);
    }
    return;
  }
  writeFileSync(outPath, next);
}

if (
  process.argv[1] &&
  resolve(process.argv[1]) === fileURLToPath(import.meta.url)
) {
  main(process.argv.slice(2));
}
