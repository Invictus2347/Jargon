import type { SessionSnapshotV1 } from "./generated/contracts";

/** Display the consent already held by native authority without granting a new session. */
export function displayedPracticeConsent(
  locallyOptedIn: boolean,
  snapshot: SessionSnapshotV1 | null,
): boolean {
  return (
    locallyOptedIn ||
    (snapshot?.scope === "synthetic_practice" &&
      snapshot.session !== null &&
      ["practising", "processing", "ready"].includes(snapshot.phase))
  );
}
