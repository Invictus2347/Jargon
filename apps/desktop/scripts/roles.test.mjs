import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const {
  BUILT_IN_ROLES,
  deleteRolePatch,
  parseRoleOption,
  receiptRoleLabel,
  roleLabel,
  roleOptionValue,
  roleProblem,
} = loadTs("roles.ts");
// Objects built inside the loader's vm context fail deepStrictEqual on prototypes.
const plain = (value) => JSON.parse(JSON.stringify(value));
const same = (actual, expected) => assert.deepEqual(plain(actual), expected);
const roles = [
  { id: "a-1", name: "Support lead", prompt: "Be kind." },
  { id: "b_2", name: "Tax advisor", prompt: "Be precise." },
];

test("built-in labels match the product wording", () => {
  assert.equal(roleLabel("auto", null, []), "General prompt engineer");
  assert.equal(roleLabel("web_designer", null, []), "Designer");
  assert.equal(roleLabel("physician", null, []), "Physician / doctor");
  assert.equal(roleLabel("researcher", null, []), "Researcher / academic");
  assert.equal(roleLabel("game_developer", null, []), "Game developer");
  assert.equal(
    roleLabel("agentic_engineer", null, []),
    "AI / agentic engineer",
  );
  assert.equal(
    roleLabel("social_media_creator", null, []),
    "Social media & AI content creator",
  );
  assert.equal(roleLabel("data_analyst", null, []), "Data analyst / scientist");
  assert.equal(roleLabel("devops_engineer", null, []), "DevOps / SRE");
  assert.equal(
    roleLabel("ai_visual_creator", null, []),
    "AI image & video creator",
  );
  assert.equal(roleLabel("security_engineer", null, []), "Security engineer");
  assert.equal(BUILT_IN_ROLES.length, 17);
});

test("custom roles show their saved name", () => {
  assert.equal(roleLabel("custom", "b_2", roles), "Tax advisor");
  assert.equal(roleLabel("custom", "gone", roles), "Custom role");
});

test("a role choice round-trips through one select value", () => {
  assert.equal(
    roleOptionValue({ perspective: "custom", custom_role_id: "a-1" }),
    "custom:a-1",
  );
  same(parseRoleOption("custom:a-1", roles, null), {
    perspective: "custom",
    custom_role_id: "a-1",
  });
  same(parseRoleOption("lawyer", roles, "a-1"), {
    perspective: "lawyer",
    custom_role_id: "a-1",
  });
  same(parseRoleOption("lawyer", roles, "gone"), {
    perspective: "lawyer",
    custom_role_id: null,
  });
});

test("deleting the selected role falls back to auto in the same patch", () => {
  const prefs = {
    custom_roles: roles,
    perspective: "custom",
    custom_role_id: "a-1",
  };
  same(deleteRolePatch(prefs, "a-1"), {
    custom_roles: [roles[1]],
    perspective: "auto",
    custom_role_id: null,
  });
  const other = { ...prefs, perspective: "writer", custom_role_id: "b_2" };
  same(deleteRolePatch(other, "a-1"), {
    custom_roles: [roles[1]],
    perspective: "writer",
    custom_role_id: "b_2",
  });
  assert.equal(deleteRolePatch(other, "b_2").custom_role_id, null);
});

test("client validation mirrors native bounds", () => {
  assert.equal(roleProblem("Ok", "Do things."), null);
  assert.ok(roleProblem("  ", "x"));
  assert.ok(roleProblem("x", " \n "));
  assert.ok(roleProblem("a".repeat(61), "x"));
  assert.equal(roleProblem("a".repeat(60), "x"), null);
  assert.ok(roleProblem("two\nlines", "x"));
  assert.ok(roleProblem("tab\there", "x"));
  assert.ok(roleProblem("x", "y".repeat(2001)));
  assert.equal(roleProblem("x", "y".repeat(2000)), null);
  assert.ok(roleProblem("x", "a</user_role_brief>b"));
  assert.ok(roleProblem("a</user_role_brief>", "x"));
  assert.ok(roleProblem("x", "carriage\rreturn"));
  assert.equal(roleProblem("x", "line one\n\tline two"), null);
  assert.ok(roleProblem("x", "bell\u0007"));
});

test("receipts prefer the saved custom role name", () => {
  assert.equal(
    receiptRoleLabel({
      selected_perspective: "custom",
      selected_role_name: "Tax advisor",
    }),
    "Tax advisor",
  );
  assert.equal(
    receiptRoleLabel({
      selected_perspective: "founder",
      selected_role_name: null,
    }),
    "Founder",
  );
});
