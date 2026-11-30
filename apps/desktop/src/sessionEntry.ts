import type { DictationSnapshot, Preferences } from "./generated/contracts";

/** Read only the native receipt bound to the current session generation. */
export function sessionModeEntry(
  snapshot: DictationSnapshot | null | undefined,
) {
  return snapshot?.session &&
    snapshot.session.generation === snapshot.generation
    ? (snapshot.mode_entry ?? null)
    : null;
}
export function effectiveSessionPreferences(
  preferences: Preferences | null,
  snapshot: DictationSnapshot | null | undefined,
  contextual: boolean,
): Preferences | null {
  if (!preferences) return null;
  const entry = sessionModeEntry(snapshot);
  if (!contextual && !entry) return preferences;
  const effective = { ...preferences };
  if (contextual) {
    effective.mode = "jargon";
    effective.context_enabled = true;
  }
  if (entry === "plain") effective.mode = "dictate";
  if (entry === "prompt") {
    effective.mode = "jargon";
    effective.output_intent = "prompt";
  }
  return effective;
}
