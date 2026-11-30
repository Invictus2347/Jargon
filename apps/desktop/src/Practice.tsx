import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { practiceCommand } from "./ipc";
import { displayedPracticeConsent } from "./sessionView";
import type {
  LifecycleEventV1,
  PracticeCommandV1,
  SessionSnapshotV1,
} from "./generated/contracts";
const phaseLabel: Record<string, string> = {
  idle: "Ready for Practice",
  practising: "Practice session active",
  processing: "Preparing the synthetic Original",
  ready: "Synthetic Original ready",
  cancelled: "Practice cancelled — text cleared",
};
/** A walk through Begin, Stop and Cancel on a fixed synthetic example; never records. */
export default function Practice() {
  const [snapshot, setSnapshot] = useState<SessionSnapshotV1 | null>(null);
  const latest = useRef<SessionSnapshotV1 | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [consent, setConsent] = useState(false);
  const [trace, setTrace] = useState<string[]>([]);
  const [bridgeReady, setBridgeReady] = useState(false);
  const accept = useCallback((next: SessionSnapshotV1) => {
    if (
      !latest.current ||
      next.event_sequence >= latest.current.event_sequence
    ) {
      latest.current = next;
      setSnapshot(next);
    }
  }, []);
  const refresh = useCallback(async () => {
    accept(await practiceCommand({ kind: "get_session_snapshot" }));
  }, [accept]);
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void (async () => {
      try {
        const release = await listen<LifecycleEventV1>(
          "practice-lifecycle-v1",
          ({ payload }) => {
            if (disposed) return;
            const current = latest.current;
            if (current && payload.event_sequence <= current.event_sequence)
              return;
            if (
              current &&
              payload.event_sequence !== current.event_sequence + 1
            ) {
              void refresh().catch(() =>
                setError(
                  "A session update was missed. Refresh the native snapshot.",
                ),
              );
            }
            // Events carry full native snapshots; no renderer-generated lifecycle state.
            accept(payload.snapshot);
            setTrace((rows) => [
              ...rows.slice(-11),
              `${payload.event_sequence} · ${payload.kind} · generation ${payload.generation} · revision ${payload.revision_id ?? "none"}`,
            ]);
          },
        );
        if (disposed) {
          release();
          return;
        }
        unlisten = release;
        await refresh();
        if (!disposed) setBridgeReady(true);
      } catch {
        if (!disposed)
          setError(
            "Jargon could not reach its native Practice service. Open the Jargon app or quit and reopen it.",
          );
      }
    })();
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [accept, refresh]);
  // Recover a dropped final event even when no subsequent lifecycle event arrives.
  useEffect(() => {
    if (!bridgeReady) return;
    const timer = window.setInterval(() => {
      void refresh().catch(() =>
        setError(
          "Native session updates are unavailable. Quit and reopen Jargon.",
        ),
      );
    }, 1500);
    return () => window.clearInterval(timer);
  }, [bridgeReady, refresh]);
  const act = async (command: PracticeCommandV1) => {
    setBusy(true);
    setError("");
    try {
      accept(await practiceCommand(command));
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : "Native command failed. Refresh the session and try again.",
      );
    } finally {
      setBusy(false);
    }
  };
  const active =
    snapshot && ["practising", "processing", "ready"].includes(snapshot.phase);
  return (
    <>
      {error && (
        <div role="alert" className="error alert-banner">
          <strong>{error}</strong>
          <div className="alert-actions">
            <button onClick={() => void act({ kind: "get_session_snapshot" })}>
              Refresh native snapshot
            </button>
          </div>
        </div>
      )}
      <section className="section" aria-labelledby="practice-heading">
        <div className="section-heading">
          <h2 id="practice-heading">TRY JARGON</h2>
          <span>Private · on this Mac</span>
        </div>
        <div className="card practice-card">
          <div className="card-top">
            <div className="icon-tile" aria-hidden="true">
              <img src="/brand/monogram.svg" alt="" width="27" height="27" />
            </div>
            <div>
              <h3>Take a practice run</h3>
              <p>Explore Begin, Stop, and Cancel with a synthetic example.</p>
            </div>
          </div>
          <p className="practice-note">
            Practice never listens to your microphone. No screen, model,
            provider, clipboard, or insertion is used.
          </p>
          <label className="consent">
            <input
              type="checkbox"
              checked={displayedPracticeConsent(consent, snapshot)}
              disabled={!!active || busy}
              onChange={(event) => setConsent(event.target.checked)}
            />
            <span>Use the fixed synthetic Practice example.</span>
          </label>
          <div
            className="session-status"
            role="status"
            aria-live="polite"
            aria-atomic="true"
          >
            <span className="status-dot" aria-hidden="true" />
            {snapshot
              ? phaseLabel[snapshot.phase]
              : "Connecting to native Practice…"}
          </div>
          <div className="actions">
            <button
              className="primary"
              disabled={!bridgeReady || !consent || !!active || busy}
              onClick={() =>
                void act({ kind: "begin", practice_consent: consent })
              }
            >
              Begin Practice
            </button>
            <button
              disabled={
                !snapshot?.session || snapshot.phase !== "practising" || busy
              }
              onClick={() =>
                snapshot?.session &&
                void act({ kind: "stop", session: snapshot.session })
              }
            >
              Stop Practice
            </button>
            <button
              disabled={!snapshot?.session || !active || busy}
              onClick={() =>
                snapshot?.session &&
                void act({ kind: "cancel", session: snapshot.session })
              }
            >
              Cancel Practice
            </button>
          </div>
        </div>
      </section>
      <section
        aria-labelledby="original-heading"
        className="original-section section"
      >
        <div className="section-heading">
          <h2 id="original-heading">ORIGINAL</h2>
          <span>Synthetic · unchanged</span>
        </div>
        <div className="card original-card">
          {snapshot?.original ? (
            <>
              <label className="sr-only" htmlFor="original">
                Synthetic Original, read only
              </label>
              <textarea
                id="original"
                readOnly
                value={snapshot.original.text}
                spellCheck={false}
              />
              <div className="original-footer">
                <span>Fixed Practice text. No transcription or rewrite.</span>
                <button
                  onClick={() => void act({ kind: "dismiss" })}
                  disabled={busy}
                >
                  Dismiss
                </button>
              </div>
            </>
          ) : (
            <p className="empty-original">
              {snapshot?.phase === "processing"
                ? "Native Practice is preparing the fixed example. You can still cancel."
                : "Your synthetic Original will appear here after Stop. You can select and inspect it."}
            </p>
          )}
        </div>
      </section>
      <section className="section card details">
        <h2>Native session</h2>
        <p>
          Practice has no persistent transcript or content logs. These in-memory
          diagnostics contain lifecycle metadata only.
        </p>
        <dl>
          <dt>State</dt>
          <dd>{snapshot?.phase ?? "Unavailable"}</dd>
          <dt>Session</dt>
          <dd>{snapshot?.session?.session_id ?? "None"}</dd>
          <dt>Generation / revision</dt>
          <dd>
            {snapshot
              ? `${snapshot.generation} / ${snapshot.session?.revision_id ?? "none"}`
              : "Unavailable"}
          </dd>
          <dt>Event sequence</dt>
          <dd>{snapshot?.event_sequence ?? "Unavailable"}</dd>
          <dt>Schema</dt>
          <dd>{snapshot?.schema_version ?? "Unavailable"}</dd>
        </dl>
        <div className="actions">
          <button onClick={() => window.location.reload()}>
            Reload interface
          </button>
          <button
            disabled={!bridgeReady || busy}
            onClick={() => void act({ kind: "dismiss" })}
          >
            Dismiss
          </button>
        </div>
        <p className="small">
          Reload rehydrates the native session. Dismiss clears it and
          invalidates pending work.
        </p>
        <details>
          <summary>Recent native lifecycle events</summary>
          <pre>
            {trace.length
              ? trace.join("\n")
              : "No events observed since the interface opened."}
          </pre>
        </details>
      </section>
    </>
  );
}
