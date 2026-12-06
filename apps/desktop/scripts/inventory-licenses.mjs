import {
  readFileSync,
  writeFileSync,
  readdirSync,
  existsSync,
  realpathSync,
} from "node:fs";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import path from "node:path";
import { supplementalNotices, pinnedNotices } from "./license-supplements.mjs";
const notices = new Map();
const packages = [];
const packageKeys = new Set();
function noticeFiles(directory) {
  return readdirSync(directory, { withFileTypes: true })
    .filter(
      (entry) =>
        entry.isFile() &&
        /^(licen[cs]e|copying|notice|copyright)([._-]|$)/i.test(entry.name),
    )
    .map((entry) => path.join(directory, entry.name));
}
function add(ecosystem, name, version, license, source, directory) {
  const key = `${ecosystem}:${name}@${version}:${source}`;
  if (packageKeys.has(key)) return;
  packageKeys.add(key);
  const ids = [];
  const vendored = [];
  const references = [];
  const provenance = [];
  const texts = noticeFiles(directory).map((file) => ({
    text: readFileSync(file, "utf8"),
    label: path.basename(file),
  }));
  texts.push(...supplementalNotices(ecosystem, name, version, directory));
  texts.push(...pinnedNotices(ecosystem, name, version));
  for (const {
    text,
    label,
    component,
    reference,
    provenance: sourceProvenance,
  } of texts) {
    const hash = createHash("sha256").update(text).digest("hex");
    if (!notices.has(hash)) notices.set(hash, { text, packages: [] });
    notices
      .get(hash)
      .packages.push(
        `${ecosystem}:${name}@${version} (${label}${component ? `; vendored ${component}` : ""})`,
      );
    if (sourceProvenance) provenance.push(sourceProvenance);
    if (reference) references.push({ file: label, notice_sha256: hash });
    else if (component)
      vendored.push({ component, file: label, notice_sha256: hash });
    else ids.push(hash);
  }
  packages.push({
    ecosystem,
    name,
    version,
    license: license ?? "UNKNOWN",
    source,
    notice_sha256: ids,
    ...(provenance.length ? { notice_provenance: provenance } : {}),
    ...(references.length
      ? {
          referenced_notices: references,
          package_notice_gap:
            "Full package license text and attribution completeness remain unresolved; referenced standards are supplemental only.",
        }
      : {}),
    ...(vendored.length ? { vendored_notices: vendored } : {}),
    notice_status: ids.length
      ? "text inventoried"
      : "metadata only; consult pinned upstream source before redistribution",
  });
}
const metadata = JSON.parse(
  execFileSync(
    "cargo",
    [
      "metadata",
      "--offline",
      "--locked",
      "--format-version",
      "1",
      "--filter-platform",
      "aarch64-apple-darwin",
    ],
    { encoding: "utf8", maxBuffer: 40 * 1024 * 1024 },
  ),
);
const resolved = new Set(metadata.resolve.nodes.map((entry) => entry.id));
for (const pkg of metadata.packages)
  if (pkg.source && resolved.has(pkg.id))
    add(
      "cargo",
      pkg.name,
      pkg.version,
      pkg.license,
      pkg.source,
      path.dirname(pkg.manifest_path),
    );
const visited = new Set();
function walk(modules) {
  if (!existsSync(modules)) return;
  for (const entry of readdirSync(modules)) {
    if (entry.startsWith(".")) continue;
    const dir = path.join(modules, entry);
    if (entry.startsWith("@")) {
      for (const child of readdirSync(dir)) visit(path.join(dir, child));
    } else visit(dir);
  }
}
function visit(dir) {
  const real = realpathSync(dir);
  if (visited.has(real) || !existsSync(path.join(real, "package.json"))) return;
  visited.add(real);
  const pkg = JSON.parse(readFileSync(path.join(real, "package.json"), "utf8"));
  add(
    "npm",
    pkg.name,
    pkg.version,
    pkg.license,
    `https://registry.npmjs.org/${pkg.name}/${pkg.version}`,
    real,
  );
  walk(path.join(real, "node_modules"));
}
walk("node_modules");
packages.sort((a, b) =>
  `${a.ecosystem}:${a.name}:${a.version}`.localeCompare(
    `${b.ecosystem}:${b.name}:${b.version}`,
  ),
);
writeFileSync(
  "licenses/dependencies.json",
  JSON.stringify(
    {
      scope:
        "Locked Apple Silicon macOS build graph and installed frontend/build dependencies; inventory, not legal redistribution clearance.",
      lockfiles: ["bun.lock", "Cargo.lock"],
      packages,
    },
    null,
    2,
  ) + "\n",
);
writeFileSync(
  "licenses/THIRD-PARTY-NOTICES.txt",
  [...notices.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(
      ([hash, data]) =>
        `Notice SHA-256: ${hash}\nPackages: ${data.packages.sort().join(", ")}\n\n${data.text}\n`,
    )
    .join("\n----------------------------------------\n\n"),
);
console.log(
  `Inventoried ${packages.length} dependencies, ${notices.size} unique notice texts; ${packages.filter((p) => !p.notice_sha256.length).length} metadata-only entries.`,
);

writeFileSync(
  "licenses/sbom.cdx.json",
  JSON.stringify(
    {
      bomFormat: "CycloneDX",
      specVersion: "1.6",
      version: 1,
      metadata: {
        component: { type: "application", name: "Jargon", version: "0.1.1" },
        properties: [
          {
            name: "jargon:scope",
            value:
              "Apple Silicon build and test dependency inventory; not legal clearance or release qualification",
          },
        ],
      },
      components: packages.map((p) => ({
        type: "library",
        name: p.name,
        version: p.version,
        "bom-ref": `${p.ecosystem}:${p.name}@${p.version}`,
        purl: `pkg:${p.ecosystem}/${p.name.replace("@", "%40")}@${p.version}`,
        properties: [
          { name: "jargon:declared-license", value: p.license },
          { name: "jargon:notice-status", value: p.notice_status },
        ],
        externalReferences: [
          {
            type: "distribution",
            url: p.source.startsWith("registry+")
              ? p.source.slice(9)
              : p.source,
          },
        ],
      })),
    },
    null,
    2,
  ) + "\n",
);
