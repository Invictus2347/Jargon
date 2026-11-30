import { invoke } from "@tauri-apps/api/core";
import type {
  ApiResponseV1,
  CommandEnvelopeV1,
  DiagnosticsCommand,
  DiagnosticsSnapshot,
  DictationKey,
  DictationSnapshot,
  HistoryCommand,
  HistoryReply,
  InvocationHostCommand,
  InvocationHostView,
  ModelAvailabilitySnapshot,
  OcrCommand,
  OcrHostView,
  PracticeCommandV1,
  PreparationCommand,
  PreparationView,
  ProfileCommand,
  ProfileReply,
  RecognitionCommand,
  RecognitionReply,
  RegistryCommand,
  RegistryView,
  ReplyCommand,
  ReplyHostView,
  ScreenshotCommand,
  SessionSnapshotV1,
  UpdateCommand,
  UpdateView,
} from "./generated/contracts";
import type { DryRunInput, DryRunReply } from "./generated/dry-run";
import type {
  DeleteMapping,
  LibraryState,
  MappingDraft,
  MappingPreview,
  MappingPreviewRequest,
  MappingVersion,
  MappingWrite,
  RestoreMapping,
  VersionRef,
} from "./mappingTypes";
import type { CodePhrasePreview, CodePhraseResult } from "./codePhraseTypes";
import type {
  ImportChoice,
  ImportSession,
  PortableFormat,
} from "./LibraryPortability";

/** Sends `command` as the JSON `payload` of the native command `name`. */
export function call<Command, Reply>(
  name: string,
  command: Command,
): Promise<Reply> {
  return invoke<Reply>(name, { payload: JSON.stringify(command) });
}

export async function practiceCommand(
  command: PracticeCommandV1,
): Promise<SessionSnapshotV1> {
  const response = await call<CommandEnvelopeV1, ApiResponseV1>(
    "practice_ipc",
    { schema_version: "1", command },
  );
  if (response.outcome === "rejected") throw new Error(response.error.message);
  return response.snapshot;
}

export const registryCommand = (command: RegistryCommand) =>
  call<RegistryCommand, RegistryView>("capability_registry_ipc", command);
export const diagnosticsCommand = (command: DiagnosticsCommand) =>
  call<DiagnosticsCommand, DiagnosticsSnapshot>("diagnostics_ipc", command);
/** No renderer text, provenance, timestamp or file path is accepted as native authority. */
export const historyCommand = (command: HistoryCommand) =>
  call<HistoryCommand, HistoryReply>("history_ipc", command);
export const invocationCommand = (command: InvocationHostCommand) =>
  call<InvocationHostCommand, InvocationHostView>("invocation_ipc", command);
export const getModelAvailability = () =>
  call<{ kind: "get" }, ModelAvailabilitySnapshot>("model_availability_ipc", {
    kind: "get",
  });
export const ocrCommand = (command: OcrCommand) =>
  call<OcrCommand, OcrHostView>("ocr_ipc", command);
export const preparationCommand = (command: PreparationCommand) =>
  call<PreparationCommand, PreparationView>("preparation_ipc", command);
export const profileCommand = (command: ProfileCommand) =>
  call<ProfileCommand, ProfileReply>("profile_ipc", command);
export const recognitionCommand = (command: RecognitionCommand) =>
  call<RecognitionCommand, RecognitionReply>("recognition_ipc", command);
export const replyCommand = (command: ReplyCommand) =>
  call<ReplyCommand, ReplyHostView>("reply_ipc", command);
export const screenshotCommand = <T>(command: ScreenshotCommand) =>
  call<ScreenshotCommand, T>("screenshot_ipc", command);
export const dryRunAvailable = () => invoke<boolean>("dry_run_available");
export const compileDryRun = (input: DryRunInput) =>
  call<DryRunInput, DryRunReply>("dry_run_compile", input);
export const updateRecovery = (command: UpdateCommand, expectedEpoch: number) =>
  invoke<UpdateView>("update_recovery_ipc", {
    payload: JSON.stringify(command),
    expectedEpoch,
  });

type LibraryCommand =
  | { kind: "list" }
  | { kind: "save"; write: MappingWrite }
  | { kind: "delete"; write: DeleteMapping }
  | { kind: "restore"; write: RestoreMapping }
  | { kind: "history"; mapping_id: string }
  | { kind: "preview"; request: MappingPreviewRequest };
const library = <Reply>(command: LibraryCommand) =>
  call<LibraryCommand, Reply>("library_ipc", command);
export const loadLibrary = () => library<LibraryState>({ kind: "list" });
export const saveMapping = (write: MappingWrite) =>
  library<LibraryState>({ kind: "save", write });
export const deleteMapping = (write: DeleteMapping) =>
  library<LibraryState>({ kind: "delete", write });
export const restoreMapping = (write: RestoreMapping) =>
  library<LibraryState>({ kind: "restore", write });
export const mappingHistory = (mappingId: string) =>
  library<MappingVersion[]>({ kind: "history", mapping_id: mappingId });
export const previewMapping = (request: MappingPreviewRequest) =>
  library<MappingPreview>({ kind: "preview", request });

interface PhraseState {
  snapshot: DictationSnapshot;
  result: CodePhraseResult | null;
}
type PhraseCommand =
  | { kind: "get"; session: DictationKey }
  | { kind: "invoke"; version: VersionRef }
  | { kind: "choose"; session: DictationKey; version: VersionRef }
  | { kind: "sample" }
  | { kind: "preview"; request: MappingPreviewRequest };
const phrase = <Reply>(command: PhraseCommand) =>
  call<PhraseCommand, Reply>("phrase_ipc", command);
export const phraseState = (session: DictationKey) =>
  phrase<PhraseState>({ kind: "get", session });
export const invokePhrase = (version: VersionRef) =>
  phrase<PhraseState>({ kind: "invoke", version });
export const choosePhrase = (session: DictationKey, version: VersionRef) =>
  phrase<PhraseState>({ kind: "choose", session, version });
export const phraseSample = () => phrase<MappingDraft>({ kind: "sample" });
export const previewPhrase = (request: MappingPreviewRequest) =>
  phrase<CodePhrasePreview>({ kind: "preview", request });

type PortabilityCommand =
  | { kind: "preview"; format: PortableFormat }
  | { kind: "apply"; token: string; choices: ImportChoice[] }
  | { kind: "export"; selected: VersionRef[]; format: PortableFormat }
  | { kind: "dismiss" };
const portability = <Reply>(command: PortabilityCommand) =>
  call<PortabilityCommand, Reply>("portability_ipc", command);
export const pickImport = (format: PortableFormat) =>
  portability<ImportSession | null>({ kind: "preview", format });
export const applyImport = (token: string, choices: ImportChoice[]) =>
  portability<LibraryState>({ kind: "apply", token, choices });
export const exportLibrary = (selected: VersionRef[], format: PortableFormat) =>
  portability<boolean>({ kind: "export", selected, format });
export const dismissImport = () => portability<void>({ kind: "dismiss" });
