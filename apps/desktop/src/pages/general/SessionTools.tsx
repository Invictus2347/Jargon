import { SelectionPane } from "../../SelectionPane";
import { WindowPane } from "../../WindowPane";
import { ReplyPane } from "../../ReplyPane";
import { OcrPane } from "../../OcrPane";
import { ScreenshotPane } from "../../ScreenshotPane";
import { CleanupPane } from "../../RecognitionPane";
import { RememberCorrection } from "../../RememberCorrection";
import { PreparationPane } from "../../PreparationPane";
import { InvocationHostPane } from "../../InvocationHostPane";
import {
  compositionCommand,
  defaultComposeOptions,
} from "../../compositionIpc";
import { saveMapping } from "../../ipc";
import type { AppState } from "../../useAppState";
/** The disclosures under a ready dictation: context to add, and further tools. */
export function SessionTools({ app }: { app: AppState }) {
  const {
    snapshot,
    editing,
    setEditing,
    busy,
    literal,
    effectivePreferences,
    privacyEpoch,
    latestPrivacyEpoch,
    accept,
    setError,
    permissions,
    library,
    setLibrary,
  } = app;
  if (snapshot?.phase !== "ready") return null;
  return (
    <>
      {!editing && (
        <details className="row-disclosure section">
          <summary>
            Add context
            <span className="summary-meta">Selection, window, reply</span>
          </summary>
          <div className="disclosure-body">
            <SelectionPane
              key={`selection-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.generation}:${snapshot.session?.revision_id}`}
              snapshot={snapshot}
              visible={!editing}
              modeAllowsContext={
                effectivePreferences?.mode === "jargon" && !literal
              }
              busy={busy}
              onSnapshot={accept}
              onEdit={() => setEditing(true)}
            />
            <WindowPane
              key={`window-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.generation}:${snapshot.session?.revision_id}`}
              snapshot={snapshot}
              visible={!editing}
              modeAllowsContext={
                effectivePreferences?.mode === "jargon" && !literal
              }
              busy={busy}
              onSnapshot={accept}
              onEdit={() => setEditing(true)}
            />
            <ReplyPane
              key={`reply-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.generation}`}
              snapshot={snapshot}
              visible={
                !editing && !literal && effectivePreferences?.mode === "jargon"
              }
              busy={busy}
              onSnapshot={accept}
              onCompose={() => {
                if (snapshot.session)
                  void compositionCommand({
                    kind: "compose",
                    session: snapshot.session,
                    options: defaultComposeOptions,
                    rewrite_expanded_prompt: false,
                  }).catch((error: unknown) => setError(String(error)));
              }}
            />
            <OcrPane
              snapshot={snapshot}
              privacyEpoch={privacyEpoch}
              visible={
                !editing && !literal && effectivePreferences?.mode === "jargon"
              }
              busy={busy}
              onSnapshot={accept}
            />
            <ScreenshotPane
              snapshot={snapshot}
              privacyEpoch={privacyEpoch}
              visible={
                !editing &&
                !literal &&
                effectivePreferences?.mode === "jargon" &&
                // Hidden for a rewriter that cannot take images.
                (permissions?.context.images ?? false)
              }
              busy={busy}
              onSnapshot={accept}
            />
          </div>
        </details>
      )}
      <details className="row-disclosure section">
        <summary>
          More tools
          <span className="summary-meta">Cleanup, corrections, skills</span>
        </summary>
        <div className="disclosure-body">
          {!editing && (
            <CleanupPane
              key={`cleanup-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.generation}:${snapshot.session?.revision_id}`}
              snapshot={snapshot}
              busy={busy}
              onSnapshot={accept}
            />
          )}
          {!editing && (
            <RememberCorrection
              key={`remember-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.generation}:${snapshot.session?.revision_id}`}
              library={library}
              original={snapshot.original ?? ""}
              draft={snapshot.draft ?? ""}
              busy={busy}
              onSave={async (write) => {
                const epoch = latestPrivacyEpoch.current;
                const saved = await saveMapping(write);
                if (epoch === latestPrivacyEpoch.current) setLibrary(saved);
              }}
            />
          )}
          <PreparationPane
            key={`prepare-${privacyEpoch}:${snapshot.session?.revision_id}`}
            snapshot={snapshot}
            visible={!editing}
            busy={busy}
            literal={literal}
          />
          {!editing && !literal && (
            <InvocationHostPane
              key={`invocation-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.revision_id}`}
              snapshot={snapshot}
              privacyEpoch={privacyEpoch}
              busy={busy}
            />
          )}
        </div>
      </details>
    </>
  );
}
