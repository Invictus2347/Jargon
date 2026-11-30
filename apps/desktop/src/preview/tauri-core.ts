// Dev-only stand-in for @tauri-apps/api/core (see docs/PREVIEW.md).
import { dispatch } from "./handlers";
export async function invoke<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  // Match the real bridge: results are structured-cloned JSON, never shared refs.
  const result = await dispatch(command, args ?? {});
  return (result === undefined ? null : structuredClone(result)) as T;
}
