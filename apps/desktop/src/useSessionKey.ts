import { useMemo } from "react";
import type { DictationKey } from "./generated/contracts";

/**
 * The session's identity as one object that stays the same until its id,
 * generation or revision changes, so effects keyed on it re-run exactly then.
 */
export function useSessionKey(
  session: DictationKey | null | undefined,
): DictationKey | null {
  const id = session?.session_id;
  const generation = session?.generation;
  const revision = session?.revision_id;
  return useMemo(
    () =>
      id === undefined || generation === undefined || revision === undefined
        ? null
        : { session_id: id, generation, revision_id: revision },
    [id, generation, revision],
  );
}
