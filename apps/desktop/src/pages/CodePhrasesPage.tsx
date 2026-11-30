import { CodePhrases } from "../CodePhrases";
import {
  saveMapping,
  deleteMapping,
  restoreMapping,
  mappingHistory,
  invokePhrase,
  phraseSample,
  previewPhrase,
} from "../ipc";
import type { AppState } from "../useAppState";
export function CodePhrasesPage({ app }: { app: AppState }) {
  const {
    privacyEpoch,
    library,
    setLibrary,
    busy,
    active,
    editing,
    libraryError,
    accept,
    go,
  } = app;
  return (
    <CodePhrases
      key={privacyEpoch}
      library={library}
      busy={busy || active || editing}
      error={libraryError}
      onSave={async (write) => {
        setLibrary(await saveMapping(write));
      }}
      onDelete={async (write) => {
        setLibrary(await deleteMapping(write));
      }}
      onRestore={async (write) => {
        setLibrary(await restoreMapping(write));
      }}
      onHistory={mappingHistory}
      onSample={phraseSample}
      onPreviewInstruction={previewPhrase}
      onInvoke={async (version) => {
        const response = await invokePhrase(version);
        accept(response.snapshot);
        go("General");
      }}
    />
  );
}
