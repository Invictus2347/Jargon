import test from "node:test";
import assert from "node:assert/strict";
import { displayedPracticeConsent } from "../src/sessionView.ts";

function nativeSnapshot(
  phase,
  session = { session_id: "practice-1", generation: 1, revision_id: 1 },
) {
  return {
    schema_version: "1",
    scope: "synthetic_practice",
    session,
    generation: 1,
    event_sequence: 1,
    monotonic_time_ms: 12,
    phase,
    original: null,
  };
}

test("renderer reload displays existing native consent without opting into a later session", () => {
  // A reload loses renderer-local checkbox state but preserves native session authority.
  for (const phase of ["practising", "processing", "ready"]) {
    assert.equal(displayedPracticeConsent(false, nativeSnapshot(phase)), true);
  }
  // Once that session ends, recovered display state must not authorize another Begin.
  assert.equal(
    displayedPracticeConsent(false, nativeSnapshot("cancelled")),
    false,
  );
  assert.equal(
    displayedPracticeConsent(false, nativeSnapshot("idle", null)),
    false,
  );
  assert.equal(displayedPracticeConsent(false, null), false);
});

test("the user's local checkbox choice remains intact across dismissal", () => {
  assert.equal(
    displayedPracticeConsent(true, nativeSnapshot("idle", null)),
    true,
  );
  assert.equal(
    displayedPracticeConsent(false, nativeSnapshot("idle", null)),
    false,
  );
  // A phase alone, without a native session identity, is not evidence of consent.
  assert.equal(
    displayedPracticeConsent(false, nativeSnapshot("practising", null)),
    false,
  );
});
