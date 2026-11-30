import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, rmSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { supplementalNotices, pinnedNotices } from "./license-supplements.mjs";

for (const [name, version, clause] of [
  ["esrecurse", "4.3.0", "Redistribution and use in source"],
  ["imurmurhash", "0.1.4", "Permission is hereby granted"],
]) {
  const notices = supplementalNotices(
    "npm",
    name,
    version,
    path.resolve("node_modules", name),
  );
  assert.equal(notices.length, 1);
  assert.ok(notices[0].text.includes(clause));
  assert.equal(notices[0].component, undefined);
  assert.deepEqual(
    supplementalNotices("npm", name, "0.0.0", "/nonexistent"),
    [],
  );
}
const dir = mkdtempSync(path.join(tmpdir(), "jargon-notice-"));
try {
  writeFileSync(
    path.join(dir, "README.md"),
    "### License\nUnreviewed replacement\n",
  );
  assert.throws(
    () => supplementalNotices("npm", "esrecurse", "4.3.0", dir),
    /source changed/,
  );
} finally {
  rmSync(dir, { recursive: true });
}
const inventory = JSON.parse(
  readFileSync("licenses/dependencies.json", "utf8"),
).packages;
const wrapper = inventory.find(
  (pkg) => pkg.name === "whisper-rs-sys" && pkg.version === "0.15.0",
);
assert.equal(wrapper.notice_sha256.length, 1);
assert.equal(wrapper.notice_status, "text inventoried");
assert.notEqual(
  wrapper.notice_sha256[0],
  wrapper.vendored_notices[0].notice_sha256,
);
assert.equal(wrapper.license, "Unlicense");
assert.equal(wrapper.vendored_notices[0].component, "whisper.cpp (MIT)");
assert.equal(
  wrapper.vendored_notices[0].notice_sha256,
  "e562a2ddfaf8280537795ac5ecd34e3012b6582a147ef69ba6a6a5c08c84757d",
);
console.log(
  "PASS: exact-package full notices, version mismatch, changed-source rejection, vendored attribution separation",
);

for (const [name, version, count] of [
  ["@esbuild/darwin-arm64", "0.25.12", 1],
  ["@rollup/rollup-darwin-arm64", "4.63.3", 1],
  ["@tauri-apps/cli-darwin-arm64", "2.11.0", 2],
]) {
  const notices = pinnedNotices("npm", name, version);
  assert.equal(notices.length, count);
  for (const notice of notices) {
    assert.ok(notice.label.includes(notice.provenance.revision));
    assert.equal(notice.provenance.name, name);
    assert.equal(notice.provenance.version, version);
  }
  assert.deepEqual(pinnedNotices("npm", name, "0.0.0"), []);
  const pkg = inventory.find(
    (pkg) => pkg.name === name && pkg.version === version,
  );
  assert.equal(pkg.notice_provenance.length, count);
  assert.equal(pkg.notice_sha256.length, count);
}
console.log(
  "PASS: immutable upstream package-version provenance and source hash validation",
);

for (const name of ["@humanfs/types", "natural-compare", "keyv"]) {
  const pkg = inventory.find((pkg) => pkg.name === name);
  assert.equal(pkg.notice_sha256.length, 1);
  assert.ok(pkg.notice_provenance[0].evidence_class);
  assert.ok(pkg.notice_provenance[0].supporting_sources.length);
}
const natural = inventory.find((pkg) => pkg.name === "natural-compare")
  .notice_provenance[0];
assert.match(natural.attribution, /2012-2015/);
assert.match(natural.evidence_class, /live/);
assert.ok(natural.retrieval.retrieval_completed_utc);
const humanfs = inventory.find((pkg) => pkg.name === "@humanfs\/types")
  .notice_provenance[0];
assert.match(humanfs.evidence_class, /sibling/);
assert.match(humanfs.attribution, /Nicholas C. Zakas/);
console.log("PASS: differentiated evidence classes and retained attribution");

const referencePackages = inventory.filter((pkg) => pkg.referenced_notices);
assert.equal(referencePackages.length, 15);
for (const pkg of referencePackages) {
  assert.deepEqual(pkg.notice_sha256, []);
  assert.match(pkg.notice_status, /^metadata only/);
  assert.match(pkg.package_notice_gap, /unresolved/);
  assert.ok(pkg.notice_provenance.every((source) => source.reference_only));
  const texts = pinnedNotices(pkg.ecosystem, pkg.name, pkg.version);
  assert.ok(texts.every((text) => text.reference));
  assert.ok(
    !pkg.notice_provenance.some((source) => source.url.includes("zlib.net")),
  );
  if (pkg.license === "MIT") {
    assert.ok(
      !pkg.notice_provenance.some((source) =>
        source.url.includes("apache.org"),
      ),
    );
    assert.ok(texts.some((text) => text.text.includes("<COPYRIGHT HOLDER>")));
  }
  if (pkg.name !== "selectors")
    assert.ok(texts.some((text) => /Apple/.test(text.text)));
}
console.log(
  "PASS: 15 package gaps retained; MIT-only scope, literal placeholders and Apple caveat preserved; challenge excluded",
);
