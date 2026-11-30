// Captures a PNG of every browser-preview state (see docs/PREVIEW.md).
//   node scripts/preview-shots.mjs --out <dir> [--only <text>] [--width 1100] [--height 760]
//        [--viewport-only] [--port 1431] [--url http://127.0.0.1:1431]
// Playwright is not a project dependency. It is resolved from, in order:
// $PLAYWRIGHT_PATH, the project, then the global npm root.
import { spawn, execFileSync } from "node:child_process";
import { createRequire } from "node:module";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const flag = (name, fallback) => {
  const at = process.argv.indexOf(`--${name}`);
  if (at < 0) return fallback;
  const next = process.argv[at + 1];
  return next && !next.startsWith("--") ? next : true;
};
const out = resolve(String(flag("out", join(root, "preview-shots"))));
const only = flag("only", "");
const width = Number(flag("width", 1100));
const height = Number(flag("height", 760));
const port = Number(flag("port", 1431));
const external = flag("url", "");
const base = external
  ? String(external).replace(/\/$/, "")
  : `http://127.0.0.1:${port}`;

async function loadPlaywright() {
  const candidates = [process.env.PLAYWRIGHT_PATH];
  try {
    candidates.push(
      join(
        execFileSync("npm", ["root", "-g"], { encoding: "utf8" }).trim(),
        "playwright",
      ),
    );
  } catch {
    /* npm unavailable */
  }
  const attempts = [
    () => import("playwright"),
    () => import("playwright-core"),
  ];
  for (const path of candidates.filter(Boolean)) {
    attempts.push(
      () =>
        import(
          pathToFileURL(createRequire(join(path, "x.js")).resolve(path)).href
        ),
    );
  }
  for (const attempt of attempts) {
    try {
      return await attempt();
    } catch {
      /* try the next location */
    }
  }
  return null;
}
const loaded = await loadPlaywright();
const playwright = loaded?.chromium ? loaded : loaded?.default;
if (!playwright) {
  console.error(
    "Playwright not found. Set PLAYWRIGHT_PATH to an installed playwright package, " +
      "or use the built-in browser pane with the URLs from docs/PREVIEW.md.",
  );
  process.exit(2);
}

let server = null;
const reachable = async () => {
  try {
    return (await fetch(`${base}/?preview`)).ok;
  } catch {
    return false;
  }
};
if (!external && !(await reachable())) {
  server = spawn(join(root, "node_modules/.bin/vite"), [], {
    cwd: root,
    env: { ...process.env, VITE_PREVIEW: "1", VITE_PREVIEW_PORT: String(port) },
    stdio: "ignore",
  });
  for (let i = 0; i < 100 && !(await reachable()); i++)
    await new Promise((r) => setTimeout(r, 200));
  if (!(await reachable())) {
    server.kill();
    console.error("vite did not start");
    process.exit(1);
  }
}
const stop = () => server?.kill();
process.on("exit", stop);

const slug = (text) =>
  text
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
const browser = await playwright.chromium.launch();
try {
  const context = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor: 2,
    colorScheme: "light",
  });
  const index = await context.newPage();
  await index.goto(`${base}/?preview`);
  await index.waitForSelector("section a");
  const states = await index.$$eval("section", (sections) =>
    sections.flatMap((section) =>
      Array.from(section.querySelectorAll("a")).map((a) => ({
        group: section.querySelector("h2").textContent,
        name: a.textContent,
        href: a.getAttribute("href"),
      })),
    ),
  );
  await index.close();
  mkdirSync(out, { recursive: true });
  const report = [];
  for (const state of states.filter((s) =>
    `${s.group} ${s.name}`.toLowerCase().includes(String(only).toLowerCase()),
  )) {
    const page = await context.newPage();
    const problems = [];
    page.on("pageerror", (error) =>
      problems.push(`pageerror: ${error.message}`),
    );
    page.on(
      "console",
      (m) => m.type() === "error" && problems.push(`console: ${m.text()}`),
    );
    await page.goto(`${base}/${state.href}`);
    await page
      .waitForSelector("html[data-preview-ready], [data-preview-overlay]", {
        timeout: 15000,
      })
      .catch(() => problems.push("state never became ready"));
    await page.waitForTimeout(900);
    // Staged animations (e.g. the first-run rewrite payoff) mark themselves busy.
    await page
      .waitForFunction(
        () => !document.querySelector("[data-preview-busy]"),
        null,
        {
          timeout: 12000,
        },
      )
      .then(() => page.waitForTimeout(700))
      .catch(() => problems.push("still busy after 12 s"));
    const missing = await page.evaluate(() => window.__previewMissing ?? []);
    const text = await page.evaluate(() => document.body.innerText);
    if (/Not available in the browser preview/.test(text))
      problems.push("UI shows an unmocked-command error");
    const file = `${slug(state.group)}--${slug(state.name)}.png`;
    await page.screenshot({
      path: join(out, file),
      fullPage:
        !state.href.includes("overlay=") && !flag("viewport-only", false),
    });
    report.push({ ...state, file, missing, problems });
    console.log(
      `${problems.length || missing.length ? "!" : "."} ${file}${missing.length ? `  missing: ${missing}` : ""}${problems.length ? `  ${problems.join("; ")}` : ""}`,
    );
    await page.close();
  }
  writeFileSync(join(out, "report.json"), JSON.stringify(report, null, 2));
  console.log(`\n${report.length} screenshots in ${out}`);
} finally {
  await browser.close();
  stop();
}
