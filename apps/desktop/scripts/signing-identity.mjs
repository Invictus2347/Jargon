// Local code-signing identity selection for `bun run bundle`. Pure functions so
// they can be tested without touching the keychain; bundle-native.mjs supplies
// the output of `security find-identity -v -p codesigning`.
//
// Why this matters: macOS ties Accessibility, Microphone and Keychain grants to
// the app's code identity. An ad-hoc ("-") signature changes on every build, so
// each rebuild silently loses those grants.

const LINE = /^\s*\d+\)\s+([0-9A-F]{40})\s+"([^"]+)"(.*)$/;

/** Parse `security find-identity -v -p codesigning` into valid identities. */
export function parseIdentities(output) {
  const found = [];
  for (const line of String(output ?? "").split("\n")) {
    const match = LINE.exec(line);
    if (!match) continue;
    const [, hash, name, rest] = match;
    // -v already drops invalid ones; stay defensive about annotated lines.
    if (/CSSMERR_|REVOKED|EXPIRED/i.test(rest)) continue;
    found.push({ hash, name });
  }
  return found;
}

/**
 * The identity to sign local builds with: the first valid "Apple Development"
 * certificate. Returns the hash instead of the name when two certificates share
 * a name, so codesign cannot be ambiguous. Null when there is none.
 */
export function pickLocalIdentity(output) {
  const development = parseIdentities(output).filter((identity) =>
    identity.name.startsWith("Apple Development:"),
  );
  const first = development[0];
  if (!first) return null;
  const duplicated = development.some(
    (identity) => identity !== first && identity.name === first.name,
  );
  return {
    name: first.name,
    hash: first.hash,
    sign: duplicated ? first.hash : first.name,
  };
}

/** Which identity a build uses, and why. Pure: callers pass what they know. */
export function resolveSigning({
  dmg,
  appleIdentity,
  localIdentity,
  findIdentityOutput,
}) {
  if (dmg) return { mode: "release", identity: appleIdentity || "-" };
  if (localIdentity) return { mode: "explicit", identity: localIdentity };
  if (appleIdentity && appleIdentity !== "-")
    return { mode: "apple", identity: appleIdentity };
  const picked = pickLocalIdentity(findIdentityOutput);
  if (picked)
    return { mode: "auto", identity: picked.sign, display: picked.name };
  return { mode: "adhoc", identity: "-" };
}

export function adhocWarning() {
  const bar = "!".repeat(72);
  return [
    bar,
    "!! JARGON IS BEING SIGNED AD-HOC: NO CODE-SIGNING CERTIFICATE WAS FOUND",
    bar,
    "!! Every rebuild gets a new code identity, so macOS will DROP:",
    "!!   - the Accessibility grant (Jargon can no longer type into apps)",
    "!!   - the Microphone grant",
    "!!   - access to the Keychain item holding the encrypted settings key",
    "!! You will have to re-grant them after every build.",
    "!!",
    "!! Fix it once:",
    "!!   1. Xcode > Settings > Accounts > add your Apple ID (a free one works).",
    '!!   2. Manage Certificates > "+" > Apple Development.',
    "!!   3. Check:  security find-identity -v -p codesigning",
    "!!   4. Re-run `bun run bundle`; it picks the identity up automatically,",
    '!!      or force one with JARGON_SIGNING_IDENTITY="Apple Development: Name (TEAMID)".',
    bar,
  ].join("\n");
}
