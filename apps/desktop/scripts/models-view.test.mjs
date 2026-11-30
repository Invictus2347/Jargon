import assert from "node:assert/strict";
import test from "node:test";
import {
  cardState,
  formatSize,
  languageSummary,
} from "../src/speechModelView.ts";

const model = (id) => ({ id, name: id });
const speech = (over = {}) => ({
  status: {
    selectedModelId: "a",
    loadedModelId: "a",
    operation: null,
    models: [
      { id: "a", installed: true, verified: true, error: null },
      { id: "b", installed: true, verified: true, error: null },
      // The backend reports "not_installed" for models that are simply absent.
      { id: "c", installed: false, verified: false, error: "not_installed" },
      { id: "d", installed: true, verified: false, error: "hash_mismatch" },
    ],
    ...over,
  },
});
const state = (id, opts = {}) =>
  cardState(
    model(id),
    speech(opts.speech),
    opts.progress ?? null,
    opts.operation ?? null,
    opts.target ?? null,
    opts.busy ?? false,
  );

test("an absent model is offered for download, never shown as broken", () => {
  assert.equal(state("c").kind, "get");
});

test("selected is active, installed-but-unselected is a one-click switch", () => {
  assert.equal(state("a").kind, "active");
  assert.equal(state("b").kind, "ready");
});

test("a damaged installed model must be deleted and re-downloaded", () => {
  assert.equal(state("d").kind, "broken");
});

test("download progress shows a percent and a determinate bar", () => {
  const s = state("c", {
    operation: { modelId: "c", phase: "downloading" },
    progress: {
      modelId: "c",
      phase: "downloading",
      completedBytes: 25,
      totalBytes: 100,
    },
  });
  assert.deepEqual(s, { kind: "working", label: "25%", fraction: 0.25 });
});

test("after the download finishes the card keeps working until the model is ready", () => {
  // Between install and select+load there is no backend operation; the
  // clicked target must not flash back to "Get".
  const s = state("c", { busy: true, target: "c" });
  assert.equal(s.kind, "working");
  assert.equal(state("b", { busy: true, target: "c" }).kind, "ready");
});

test("only the model being acted on shows work", () => {
  const s = state("b", { operation: { modelId: "c", phase: "extracting" } });
  assert.equal(s.kind, "ready");
});

test("sizes and languages stay short", () => {
  assert.equal(formatSize(478_517_071), "479 MB");
  assert.equal(formatSize(1_624_555_275), "1.6 GB");
  assert.equal(languageSummary(["en"]), "English");
  assert.equal(languageSummary(new Array(25).fill("x")), "25 languages");
});
