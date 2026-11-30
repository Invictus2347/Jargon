import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

test("a provider failure code reads as its text, and an unknown one as itself", () => {
  const { PROVIDER_ERROR_TEXT, providerErrorText } =
    loadTs("providerErrors.ts");
  for (const [code, text] of Object.entries(PROVIDER_ERROR_TEXT))
    assert.equal(providerErrorText(code), text);
  assert.equal(providerErrorText("a_code_from_later"), "a_code_from_later");
  assert.equal(providerErrorText("constructor"), "constructor");
});

test("a rejected sign-in reads right for a key route and a command-line tool", () => {
  const { providerErrorText } = loadTs("providerErrors.ts");
  const text = providerErrorText("authentication");
  assert.match(text, /Sign in again/);
  assert.match(text, /replace the key/);
});
