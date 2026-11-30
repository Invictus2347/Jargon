// Pure helpers for the Models page cards. Kept free of React so they are testable.
import type { SpeechModel, SpeechState } from "./dictation-ipc";

export type CardState =
  | { kind: "get" }
  | { kind: "working"; label: string; fraction: number | null }
  | { kind: "ready" }
  | { kind: "active" }
  | { kind: "broken"; error: string };

interface Operation {
  modelId: string;
  phase: string;
}
export interface Progress {
  modelId: string;
  phase: string;
  completedBytes: number;
  totalBytes: number;
}

export function formatSize(bytes: number): string {
  return bytes >= 1e9
    ? `${(bytes / 1e9).toFixed(1)} GB`
    : `${Math.round(bytes / 1e6)} MB`;
}

export function languageName(code: string): string {
  try {
    return new Intl.DisplayNames(["en"], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/** "English", "English, German", "25 languages". */
export function languageSummary(languages: string[]): string {
  if (languages.length <= 2) return languages.map(languageName).join(", ");
  return `${languages.length} languages`;
}

const PHASE_LABEL: Record<string, string> = {
  copying: "Copying",
  verifying: "Verifying",
  extracting: "Unpacking",
  activating: "Finishing",
  selecting: "Switching",
  loading: "Loading",
  removing: "Removing",
};

/**
 * Where a card is in its life. `target` is the model the user just acted on:
 * between a finished download and the model being warm there is no backend
 * operation, so the card keeps showing work until the result event arrives.
 */
export function cardState(
  model: SpeechModel,
  speech: SpeechState,
  progress: Progress | null,
  operation: Operation | null,
  target: string | null,
  busy: boolean,
): CardState {
  const row = speech.status.models.find((m) => m.id === model.id);
  const running =
    (operation?.modelId === model.id ? operation.phase : null) ??
    (busy && target === model.id ? "working" : null);
  if (running) {
    if (progress?.modelId === model.id && progress.phase === "downloading") {
      const fraction = progress.totalBytes
        ? Math.min(1, progress.completedBytes / progress.totalBytes)
        : null;
      return {
        kind: "working",
        label:
          fraction === null ? "Downloading" : `${Math.round(fraction * 100)}%`,
        fraction,
      };
    }
    if (running === "downloading" || running === "installing")
      return { kind: "working", label: "Downloading", fraction: 0 };
    return {
      kind: "working",
      label: PHASE_LABEL[running] ?? "Preparing",
      fraction: null,
    };
  }
  if (!row?.installed) return { kind: "get" };
  // An uninstalled model reports "not_installed"; only an installed one can be broken.
  if (row.error) return { kind: "broken", error: row.error };
  return speech.status.selectedModelId === model.id
    ? { kind: "active" }
    : { kind: "ready" };
}
