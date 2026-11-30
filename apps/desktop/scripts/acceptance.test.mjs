import test from "node:test";
import assert from "node:assert/strict";
import {
  readFileSync,
  mkdtempSync,
  mkdirSync,
  copyFileSync,
  rmSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { checkAssets } from "./check-assets.mjs";
const root = new URL("../", import.meta.url);
test("40 substantive synthetic seed cases preserve provenance and consent boundaries", () => {
  const corpus = JSON.parse(readFileSync(new URL("eval/seed-v1.json", root)));
  assert.equal(corpus.semantic_model_evaluated, false);
  assert.equal(corpus.scenarios.length, 40);
  assert.equal(new Set(corpus.scenarios.map((s) => s.id)).size, 40);
  assert.equal(new Set(corpus.scenarios.map((s) => s.request)).size, 40);
  for (const scenario of corpus.scenarios) {
    assert.equal(scenario.synthetic, true);
    assert.ok(scenario.request.length > 20);
    assert.ok(
      ["proposed", "unchanged", "needs_choice", "unavailable"].includes(
        scenario.expected_outcome,
      ),
    );
    for (const field of [
      "critical_facts",
      "permitted_sources",
      "expected_boundaries",
      "forbidden_additions",
      "allowed_use",
    ])
      assert.ok(scenario[field].length);
    assert.equal(scenario.provenance.real_person_data, false);
    assert.equal(scenario.consent.remote_submission, false);
    assert.equal(scenario.consent.device_capture, false);
    assert.equal(scenario.deletion.private_source_retained, false);
    assert.ok(scenario.license);
  }
});
test("missing canonical asset fails deliberately before bundling", () => {
  const temp = mkdtempSync(path.join(os.tmpdir(), "jargon-asset-test-"));
  try {
    const app = path.join(temp, "apps/desktop");
    mkdirSync(path.join(app, "public/brand"), { recursive: true });
    mkdirSync(path.join(temp, "brand/forest"), { recursive: true });
    for (const name of ["app-icon.svg", "monogram.svg"])
      copyFileSync(
        new URL(`public/brand/${name}`, root),
        path.join(temp, "brand/forest", name),
      );
    assert.throws(
      () => checkAssets(app),
      /Required canonical Forest asset missing: app-icon.svg/,
    );
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});
function luminance(hex) {
  const c = hex
    .match(/\w\w/g)
    .map((n) => parseInt(n, 16) / 255)
    .map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
test("ordinary Forest text, secondary text and button text exceed 4.5:1", () => {
  for (const [foreground, background] of [
    ["1c3d33", "f2f5ef"],
    ["486456", "f2f5ef"],
    ["486456", "e7eee7"],
    ["f2f5ef", "1c3d33"],
    ["335342", "dfeadf"],
    ["6e3027", "fff1ea"],
  ]) {
    const a = luminance(foreground),
      b = luminance(background);
    const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
    assert.ok(ratio >= 4.5, `${foreground}/${background}: ${ratio.toFixed(2)}`);
    console.log(`${foreground}/${background}: ${ratio.toFixed(2)}:1`);
  }
});
