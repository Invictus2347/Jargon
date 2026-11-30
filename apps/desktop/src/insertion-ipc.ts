import { call } from "./ipc";
import type {
  DictationKey,
  OutputCommand,
  OutputView,
} from "./generated/contracts";
export type { OutputCommand, OutputView };

export function outputCommand<T>(command: OutputCommand): Promise<T> {
  return call<OutputCommand, T>("insertion_ipc", command);
}
export function sameOutputSession(
  a: DictationKey | null | undefined,
  b: DictationKey,
): boolean {
  return (
    a?.session_id === b.session_id &&
    a.generation === b.generation &&
    a.revision_id === b.revision_id
  );
}
