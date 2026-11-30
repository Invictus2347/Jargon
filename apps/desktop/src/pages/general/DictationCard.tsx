import { Icon } from "../../Icons";
import { formatShortcut } from "../../shortcut";
import { dictate } from "../../dictation-ipc";
import { RecordingHalo } from "../../motion/RecordingHalo";
import { phaseLabels } from "../navigation";
import type { AppState } from "../../useAppState";
export function DictationCard({ app }: { app: AppState }) {
  const {
    snapshot,
    active,
    selected,
    modelBusy,
    speech,
    readyState,
    shell,
    settings,
    busy,
    act,
    startRecording,
    pendingModel,
    editing,
    getMeter,
    accept,
    meter,
    literal,
    setLiteral,
  } = app;
  const ready = snapshot?.phase === "ready";
  const recording = snapshot?.phase === "recording";
  // A real dictation is waiting (not a restored entry, a phrase or selected text).
  const holdsDictation =
    ready &&
    !["selected_code_phrase", "restored_history", "selection"].includes(
      String(snapshot?.source ?? ""),
    );
  return (
    <section className="section" aria-labelledby="dictation-heading">
      <div className="group practice-card">
        <div className="dictate-hero">
          <div className={`record-mark ${recording ? "is-recording" : ""}`}>
            <Icon name="mic" size={20} />
          </div>
          <div className="grow">
            <h2 id="dictation-heading">
              {holdsDictation ? "Last recording" : "Practice run"}
            </h2>
            <div className="session-status" role="status" aria-live="polite">
              <span
                className={`status-dot ${
                  recording
                    ? "recording"
                    : active
                      ? "working"
                      : !selected
                        ? "idle"
                        : ""
                }`}
              />
              {!snapshot
                ? "Connecting to Jargon…"
                : !selected && snapshot.phase === "idle"
                  ? "Needs a speech model"
                  : (modelBusy || speech?.status.operation) &&
                      snapshot.phase === "idle"
                    ? speech?.status.operation?.phase === "downloading"
                      ? "Downloading a model…"
                      : "Setting up a model…"
                    : snapshot.phase === "idle" &&
                        readyState.state === "blocked"
                      ? readyState.headline
                      : snapshot.phase === "idle" && shell?.shortcut
                        ? `Press Start, or ${
                            settings?.preferences.shortcut_behavior === "toggle"
                              ? "press"
                              : "hold"
                          } ${formatShortcut(shell.shortcut, "mac")} anywhere`
                        : phaseLabels[snapshot.phase]}
            </div>
          </div>
          <div className="actions">
            {active ? (
              <>
                <button
                  disabled={!active || busy}
                  onClick={() =>
                    snapshot?.session &&
                    void act({
                      kind: "cancel",
                      session: snapshot.session,
                    })
                  }
                >
                  Cancel
                </button>
                <button
                  className="primary"
                  disabled={!recording || busy}
                  onClick={() =>
                    snapshot?.session &&
                    void act({
                      kind: "stop",
                      session: snapshot.session,
                    })
                  }
                >
                  Stop
                </button>
              </>
            ) : (
              <button
                className="primary"
                disabled={
                  !snapshot ||
                  busy ||
                  pendingModel ||
                  !selected ||
                  ready ||
                  editing
                }
                onClick={startRecording}
              >
                Start
              </button>
            )}
          </div>
        </div>
        {recording && (
          <div className="audio-meter">
            {snapshot && (
              <RecordingHalo
                snapshot={snapshot}
                getMeter={getMeter}
                visible
                onRequestSnapshot={() => {
                  void dictate({ kind: "snapshot" })
                    .then(accept)
                    .catch(() => {});
                }}
              />
            )}
            <span>
              {Math.floor((meter?.elapsed_ms ?? 0) / 1000)}s / 120s
              {meter?.clipping ? " · Input is clipping" : ""}
            </span>
          </div>
        )}
        <label className="row">
          <span className="row-label">
            <span>Say it exactly</span>
            <small>Skips your exact-phrase swaps for this recording</small>
          </span>
          <input
            type="checkbox"
            checked={literal}
            disabled={active || busy}
            onChange={(e) => setLiteral(e.target.checked)}
          />
        </label>
      </div>
    </section>
  );
}
