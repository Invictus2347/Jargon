import type { DictationKey } from "./generated/contracts";

// Revisions advance after recognition/editing; authority belongs to this generation.
export function isContextualSession(
  current: DictationKey | null | undefined,
  captured: DictationKey | null | undefined,
): boolean {
  return (
    !!current &&
    !!captured &&
    current.session_id === captured.session_id &&
    current.generation === captured.generation
  );
}
