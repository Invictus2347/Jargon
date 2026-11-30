import assert from "node:assert/strict";
import { test } from "node:test";
import {
  adhocWarning,
  parseIdentities,
  pickLocalIdentity,
  resolveSigning,
} from "./signing-identity.mjs";

const HASH_A = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const HASH_B = "1111111111111111111111111111111111111111";
const HASH_C = "2222222222222222222222222222222222222222";
const real = `  1) ${HASH_A} "Apple Development: Example Developer (ABCDE12345)"
     1 valid identities found
`;
const several = `  1) ${HASH_B} "Developer ID Application: Acme (TEAM1)"
  2) ${HASH_A} "Apple Development: Example Developer (ABCDE12345)"
  3) ${HASH_C} "Apple Development: Other Person (ZZZZZZZZZZ)"
     3 valid identities found
`;
const none = "     0 valid identities found\n";

test("parses the real find-identity output", () => {
  assert.deepEqual(parseIdentities(real), [
    { hash: HASH_A, name: "Apple Development: Example Developer (ABCDE12345)" },
  ]);
  assert.deepEqual(parseIdentities(none), []);
  assert.deepEqual(parseIdentities(undefined), []);
});

test("picks the first valid Apple Development identity and ignores the others", () => {
  assert.equal(
    pickLocalIdentity(several).name,
    "Apple Development: Example Developer (ABCDE12345)",
  );
  assert.equal(pickLocalIdentity(none), null);
  assert.equal(
    pickLocalIdentity(
      `  1) ${HASH_B} "Developer ID Application: Acme (TEAM1)"\n`,
    ),
    null,
  );
});

test("revoked or expired entries are never chosen", () => {
  const output = `  1) ${HASH_A} "Apple Development: Old (X)" (CSSMERR_TP_CERT_EXPIRED)\n`;
  assert.equal(pickLocalIdentity(output), null);
});

test("two certificates with one name are told apart by hash", () => {
  const output = `  1) ${HASH_B} "Apple Development: Twin (T)"\n  2) ${HASH_C} "Apple Development: Twin (T)"\n`;
  assert.equal(pickLocalIdentity(output).sign, HASH_B);
});

test("an explicit identity wins, release builds never auto-pick, ad-hoc is the last resort", () => {
  assert.deepEqual(
    resolveSigning({
      dmg: false,
      appleIdentity: "",
      localIdentity: "Apple Development: Me (1)",
      findIdentityOutput: real,
    }),
    { mode: "explicit", identity: "Apple Development: Me (1)" },
  );
  assert.deepEqual(
    resolveSigning({
      dmg: true,
      appleIdentity: "",
      localIdentity: "",
      findIdentityOutput: real,
    }),
    { mode: "release", identity: "-" },
  );
  assert.equal(
    resolveSigning({
      dmg: false,
      appleIdentity: "Developer ID Application: X",
      localIdentity: "",
      findIdentityOutput: real,
    }).mode,
    "apple",
  );
  const auto = resolveSigning({
    dmg: false,
    appleIdentity: "",
    localIdentity: "",
    findIdentityOutput: real,
  });
  assert.equal(auto.mode, "auto");
  assert.equal(
    auto.display,
    "Apple Development: Example Developer (ABCDE12345)",
  );
  assert.deepEqual(
    resolveSigning({
      dmg: false,
      appleIdentity: "",
      localIdentity: "",
      findIdentityOutput: none,
    }),
    { mode: "adhoc", identity: "-" },
  );
});

test("the ad-hoc warning is loud and says what is lost and how to fix it", () => {
  const text = adhocWarning();
  assert.ok(text.split("\n").length >= 10);
  assert.match(text, /AD-HOC/);
  assert.match(text, /Accessibility/);
  assert.match(text, /Microphone/);
  assert.match(text, /Keychain/);
  assert.match(text, /find-identity/);
  assert.match(text, /JARGON_SIGNING_IDENTITY/);
});
