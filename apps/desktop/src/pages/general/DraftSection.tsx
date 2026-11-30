import { compositionCommand } from "../../compositionIpc";
import { sameOutputSession } from "../../insertion-ipc";
import { ProcessingIndicator } from "../../motion/ProcessingIndicator";
import type { AppState } from "../../useAppState";
export function DraftSection({ app }: { app: AppState }) {
  const {
    snapshot,
    editing,
    setEditing,
    busy,
    draft,
    setDraft,
    saveDraft,
    act,
    output,
  } = app;
  if (
    !snapshot ||
    !["ready", "transcribing", "recording"].includes(snapshot.phase)
  )
    return null;
  const ready = snapshot.phase === "ready";
  // When Jargon can paste into an app, that is the one primary action and Copy
  // steps back; with nowhere to paste, Copy is the primary.
  const canPaste =
    !!output &&
    sameOutputSession(snapshot.session, output.session) &&
    output.destination?.qualified === true;
  return (
    <section
      className="original-section section"
      aria-labelledby="draft-heading"
    >
      <div className="section-heading">
        <h2 id="draft-heading">Your text</h2>
        <span>{editing ? "Unsaved edits" : ""}</span>
      </div>
      <div className="group original-card">
        {ready ? (
          <>
            <label className="sr-only" htmlFor="draft">
              Editable transcript draft
            </label>
            <textarea
              id="draft"
              disabled={busy}
              value={draft}
              onChange={(e) => {
                if (!editing && snapshot.session)
                  void compositionCommand({
                    kind: "cancel",
                    session: snapshot.session,
                  }).catch(() => {});
                setEditing(true);
                setDraft(e.target.value);
              }}
              spellCheck={true}
            />
            <div className="original-footer">
              <span>
                {snapshot.source === "selected_code_phrase"
                  ? "From a code phrase"
                  : snapshot.source === "restored_history"
                    ? "Restored from history"
                    : snapshot.source === "selection"
                      ? "From Auto Prompt (selected text)"
                      : ""}
              </span>
              <div className="actions">
                <button
                  className="quiet"
                  disabled={busy}
                  onClick={() => {
                    setEditing(false);
                    void act({ kind: "dismiss" });
                  }}
                >
                  Dismiss
                </button>
                {editing ? (
                  <button
                    className="primary"
                    onClick={() => void saveDraft()}
                    disabled={busy}
                  >
                    Save edits
                  </button>
                ) : (
                  <button
                    className={canPaste ? "" : "primary"}
                    disabled={busy}
                    onClick={() =>
                      snapshot.session &&
                      void act({
                        kind: "copy_draft",
                        session: snapshot.session,
                      })
                    }
                  >
                    Copy
                  </button>
                )}
              </div>
            </div>
          </>
        ) : (
          <ProcessingIndicator snapshot={snapshot} composition={null} visible>
            <p className="empty-original">
              {snapshot.phase === "transcribing"
                ? "Transcribing on your Mac…"
                : "Listening…"}
            </p>
          </ProcessingIndicator>
        )}
      </div>
      {ready && (
        <details>
          <summary>Original</summary>
          <p className="original-text">
            {snapshot.original || "No speech recognized."}
          </p>
          <button
            onClick={() =>
              snapshot.session &&
              void act({
                kind: "copy_original",
                session: snapshot.session,
              })
            }
          >
            Copy original
          </button>
        </details>
      )}
    </section>
  );
}
