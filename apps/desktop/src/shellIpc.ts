import type { DictationKey } from "./generated/contracts";
import { invoke } from "@tauri-apps/api/core";
export interface ShellStatus {
  shortcut: string;
  shortcut_registered: boolean;
  shortcut_error: string | null;
  plain_shortcut_registered: boolean;
  prompt_shortcut_registered: boolean;
  mode_shortcut_error: string | null;
  contextual_shortcut_registered: boolean;
  contextual_shortcut_error: string | null;
  contextual_label: string | null;
  contextual_session: DictationKey | null;
  cancel_shortcut_error: string | null;
  panel_error: string | null;
  login_status:
    | "not_registered"
    | "enabled"
    | "requires_approval"
    | "unavailable";
  jargon_available: boolean;
  /** Current-layout keycaps of printable keys, by stored key name. */
  key_labels?: Record<string, string>;
}
export function shellStatus(): Promise<ShellStatus> {
  return invoke("shell_status");
}
/** Releases the global hotkeys while the shortcut recorder listens. */
export function shortcutCapture(active: boolean): Promise<void> {
  return invoke("shortcut_capture", { active });
}
