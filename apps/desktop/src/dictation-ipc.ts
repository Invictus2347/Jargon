import { invoke } from "@tauri-apps/api/core";
import { call } from "./ipc";
import type {
  DictationCommand,
  DictationReply,
  DictationSnapshot,
} from "./generated/contracts";
export async function dictate(
  command: DictationCommand,
): Promise<DictationSnapshot> {
  const reply = await call<
    { schema_version: 2; command: DictationCommand },
    DictationReply
  >("dictation_ipc", { schema_version: 2, command });
  if (reply.outcome === "rejected") throw new Error(reply.error.message);
  return reply.snapshot;
}
export interface InputDevice {
  id: string;
  name: string;
  isDefault: boolean;
}
export interface SpeechModel {
  id: string;
  name: string;
  downloadBytes: number;
  installedBytes: number;
  license: string;
  languages: string[];
  supportsTranslation: boolean;
  supportsInitialPrompt: boolean;
  supportsLanguageSelection: boolean;
  /** 0-100 relative meters and the one-line summary shown on model cards. */
  speedScore: number;
  accuracyScore: number;
  recommended: boolean;
  summary: string;
}
export interface SpeechState {
  busy: boolean;
  status: {
    selectedModelId: string | null;
    selectionError?: string | null;
    loadedModelId: string | null;
    models: {
      id: string;
      installed: boolean;
      verified: boolean;
      error: string | null;
    }[];
    operation: { modelId: string; phase: string } | null;
  };
  catalog: SpeechModel[];
}
export interface ModelProgress {
  modelId: string;
  phase: string;
  completedBytes: number;
  totalBytes: number;
}
export function modelCommand<T = unknown>(command: {
  kind: string;
  id?: string;
}): Promise<T> {
  return call<typeof command, T>("speech_ipc", command);
}
export function devices(): Promise<InputDevice[]> {
  return invoke<InputDevice[]>("input_devices");
}
