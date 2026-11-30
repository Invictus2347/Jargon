import { call } from "./ipc";
import type { Preferences } from "./generated/contracts";
export interface SettingsSnapshot {
  preferences: Preferences;
  revision: number;
  persistent: boolean;
  error: string | null;
}
type SettingsCommand =
  | { kind: "get" | "reopen" | "backup" | "restore" | "reset" }
  | { kind: "save"; expected_revision: number; preferences: Preferences };
export function settingsCommand(
  command: SettingsCommand,
): Promise<SettingsSnapshot> {
  return call<SettingsCommand, SettingsSnapshot>("settings_ipc", command);
}
