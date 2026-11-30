import assert from "node:assert/strict";
import { test } from "node:test";
import { loadTs } from "./load-ts.mjs";

const { effectiveRole, profilesUsingRole, roleIsMissing } =
  loadTs("roleUse.ts");
const roles = [{ id: "a", name: "Tax advisor", prompt: "x" }];
const prefs = {
  perspective: "writer",
  custom_role_id: null,
  custom_roles: roles,
};
const version = (id, name, values, deleted = false) => ({
  id,
  revision: 1,
  deleted,
  draft: { name, values },
});
const plain = (value) => JSON.parse(JSON.stringify(value));

test("an active profile overrides the personal role and is named", () => {
  const resolved = {
    values: { perspective: "custom", custom_role_id: "a" },
    receipt: { name: "Legal" },
  };
  assert.deepEqual(plain(effectiveRole(prefs, resolved)), {
    label: "Tax advisor",
    profileName: "Legal",
  });
  assert.deepEqual(
    plain(effectiveRole(prefs, { values: resolved.values, receipt: null })),
    { label: "Writer", profileName: null },
  );
  assert.equal(effectiveRole(null, null), null);
});

test("a deleted or unset custom role reads as missing", () => {
  assert.ok(
    roleIsMissing({ perspective: "custom", custom_role_id: "zz" }, roles),
  );
  assert.ok(
    roleIsMissing({ perspective: "custom", custom_role_id: null }, roles),
  );
  assert.ok(
    !roleIsMissing({ perspective: "custom", custom_role_id: "a" }, roles),
  );
  assert.ok(
    !roleIsMissing({ perspective: "writer", custom_role_id: "zz" }, roles),
  );
  const resolved = {
    values: { perspective: "custom", custom_role_id: "gone" },
    receipt: { name: "Legal" },
  };
  assert.equal(effectiveRole(prefs, resolved).label, "Missing role");
});

test("profilesUsingRole lists only current profiles that select the role", () => {
  const custom = { perspective: "custom", custom_role_id: "a" };
  const versions = [
    version("p1", "Old name", custom),
    version("p1", "Legal", custom),
    version("p2", "Other", { perspective: "writer", custom_role_id: "a" }),
    version("p3", "Gone", custom, true),
  ];
  assert.deepEqual(plain(profilesUsingRole(versions, "a")), ["Legal"]);
});
