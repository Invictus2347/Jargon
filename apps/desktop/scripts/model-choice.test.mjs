import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const { effectiveModel, missingModelNote, modelOptions, optionText } =
  loadTs("modelChoice.ts");
const DEFAULT = "claude-sonnet-5-5";
const list = [
  {
    id: "claude-haiku-5-5",
    displayName: "Claude Haiku 5.5",
    lifecycle: "active",
  },
  {
    id: "claude-sonnet-5-5",
    displayName: "Claude Sonnet 5.5",
    lifecycle: "active",
  },
  {
    id: "claude-sunset-1",
    displayName: "Claude Sunset 1",
    lifecycle: "deprecated",
  },
];

test("a profile with no saved model keeps the default, so existing users do not move", () => {
  assert.equal(effectiveModel(null, DEFAULT), DEFAULT);
  assert.equal(effectiveModel(undefined, DEFAULT), DEFAULT);
  assert.equal(effectiveModel("", DEFAULT), DEFAULT);
  assert.equal(effectiveModel("claude-haiku-5-5", DEFAULT), "claude-haiku-5-5");
});

test("the model in use and the default are always selectable, even with no list", () => {
  const ids = (o) => Array.from(o, (x) => x.id);
  assert.deepEqual(ids(modelOptions([], DEFAULT, DEFAULT)), [DEFAULT]);
  assert.deepEqual(ids(modelOptions([], "claude-haiku-5-5", DEFAULT)), [
    "claude-haiku-5-5",
    DEFAULT,
  ]);
  // A chosen model that has since left the account's list can still be switched away from.
  const options = modelOptions(list, "claude-gone", DEFAULT);
  assert.ok(options.some((o) => o.id === "claude-gone"));
  assert.ok(options.some((o) => o.id === DEFAULT));
  assert.equal(new Set(ids(options)).size, options.length, "no duplicates");
});

test("the picker says which models read images, from the account's own list", () => {
  const withVision = [
    {
      id: "claude-haiku-5-5",
      displayName: "Haiku",
      lifecycle: "active",
      imageInput: true,
    },
    {
      id: "claude-text-only",
      displayName: "Text",
      lifecycle: "active",
      imageInput: false,
    },
    {
      id: "claude-silent",
      displayName: "Silent",
      lifecycle: "active",
      imageInput: null,
    },
  ];
  const byId = Object.fromEntries(
    modelOptions(withVision, DEFAULT, DEFAULT).map((o) => [o.id, o]),
  );
  assert.ok(byId["claude-haiku-5-5"].notes.includes("Reads images"));
  assert.ok(byId["claude-text-only"].notes.includes("Text only"));
  // Unknown is not described as either.
  assert.ok(!byId["claude-silent"].notes.includes("Reads images"));
  assert.ok(!byId["claude-silent"].notes.includes("Text only"));
  // The pinned default's image input is documented even when the list is empty.
  assert.ok(
    modelOptions([], DEFAULT, DEFAULT)[0].notes.includes("Reads images"),
  );
});

test("only the default is described as tested; others and deprecations are said plainly", () => {
  const options = modelOptions(list, DEFAULT, DEFAULT);
  const byId = Object.fromEntries(options.map((o) => [o.id, o]));
  assert.ok(byId[DEFAULT].notes.includes("Jargon default"));
  assert.ok(!byId[DEFAULT].notes.includes("Deprecated by the provider"));
  assert.ok(
    byId["claude-sunset-1"].notes.includes("Deprecated by the provider"),
  );
  assert.ok(
    byId["claude-haiku-5-5"].notes.includes("Not yet tested with Jargon"),
  );
  assert.ok(!byId["claude-haiku-5-5"].notes.includes("Jargon default"));
  assert.match(
    optionText(byId["claude-haiku-5-5"]),
    /Claude Haiku 5\.5 \(Not yet tested/,
  );
});

test("a model the account list lacks is reported, never replaced", () => {
  assert.equal(missingModelNote(null, DEFAULT), null, "no list asked for yet");
  assert.equal(missingModelNote([], DEFAULT), null);
  assert.equal(missingModelNote(list, DEFAULT), null);
  assert.equal(typeof missingModelNote(list, "claude-gone"), "string");
});

test("a model missing from a non-empty account list is flagged", () => {
  const options = modelOptions(list, "claude-gone", DEFAULT);
  const gone = options.find((o) => o.id === "claude-gone");
  assert.ok(gone.notes.includes("Not in your account's list"));
});

test("the model list is requested once, only through requestModelList", () => {
  const calls = [];
  const invoke = async (command, args) => {
    calls.push([command, JSON.parse(args.payload)]);
    return [];
  };
  const { requestModelList } = loadTs("anthropicModels.ts", undefined, {
    "@tauri-apps/api/core": { invoke },
  });
  assert.equal(calls.length, 0, "nothing is requested until asked");
  return requestModelList().then(() => {
    assert.equal(calls.length, 1);
    assert.equal(calls[0][0], "anthropic_ipc");
    assert.equal(calls[0][1].kind, "list_models");
  });
});

test("AnthropicPane can reach the list request only from the Change model click", () => {
  const pane = readFileSync(
    fileURLToPath(new URL("../src/AnthropicPane.tsx", import.meta.url)),
    "utf8",
  );
  assert.doesNotMatch(
    pane,
    /list_models/,
    "the command string lives in anthropicModels.ts",
  );
  assert.equal(
    (pane.match(/requestModelList/g) ?? []).length,
    2,
    "one import, one call",
  );
  // The one call sits inside loadModels, and loadModels is referenced only by its definition and an onClick.
  const loader = /const loadModels = async \(\) => \{[\s\S]*?\n  \};/.exec(
    pane,
  );
  assert.ok(loader && loader[0].includes("requestModelList()"));
  const uses = pane.split("loadModels").length - 1;
  assert.equal(uses, 2, "defined once, used once");
  assert.match(pane, /onClick=\{\(\) => void loadModels\(\)\}/);
  // No effect may call it.
  for (const effect of pane.matchAll(
    /useEffect\(\(\) => \{[\s\S]*?\n  \}, \[[^\]]*\]\);/g,
  )) {
    assert.doesNotMatch(effect[0], /loadModels|requestModelList/);
  }
});

test("choosing a model never re-grants consent on the user's behalf", () => {
  const pane = readFileSync(
    fileURLToPath(new URL("../src/AnthropicPane.tsx", import.meta.url)),
    "utf8",
  );
  const choose = /const chooseModel = async[\s\S]*?\n  \};/.exec(pane);
  assert.ok(choose);
  assert.doesNotMatch(choose[0], /grant\(/);
});
