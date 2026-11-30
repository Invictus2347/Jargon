import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import type { UpdateCommand, UpdateView } from "./generated/contracts";
import { updateRecovery } from "./ipc";
export function UpdateRecoveryPane() {
  const [view, setView] = useState<UpdateView | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState<UpdateCommand["kind"] | null>(null);
  const busy = pending !== null;
  const generation = useRef(0);
  useEffect(() => {
    const id = ++generation.current;
    void updateRecovery({ kind: "get" }, 0)
      .then((v) => {
        if (id === generation.current) setView(v);
      })
      .catch((e: unknown) => {
        if (id === generation.current) setError(String(e));
      });
    return () => {
      supersede(generation);
    };
  }, []);
  async function act(command: UpdateCommand) {
    const urgentCancel =
      command.kind === "cancel" &&
      (pending === "stage_offline" || pending === "prepare_checkpoint");
    if (!view || (busy && !urgentCancel)) return;
    // A cancel invalidates the pending worker response immediately. Native IPC
    // atomically captures the current epoch; the renderer never guesses it.
    const id = ++generation.current;
    setPending(command.kind);
    setError("");
    try {
      const next = await updateRecovery(command, view.epoch);
      if (id === generation.current) setView(next);
    } catch (e: unknown) {
      if (id === generation.current) {
        setError(String(e));
        try {
          const next = await updateRecovery({ kind: "get" }, 0);
          if (id === generation.current) setView(next);
        } catch {
          setView(null);
        }
      }
    } finally {
      if (id === generation.current) setPending(null);
    }
  }
  const preview = view?.preview;
  const canCancel =
    pending === "stage_offline" ||
    pending === "prepare_checkpoint" ||
    (!busy && preview && ["staged", "checkpointed"].includes(preview.phase));
  const note =
    pending === "cancel"
      ? "Cancelling…"
      : !view
        ? error
          ? "Could not check"
          : "Checking…"
        : view.qualified
          ? "Never installs on its own"
          : "Not available in this version";
  // Nothing to offer in this build: no section at all.
  if ((!view && !error) || (view && !view.qualified && !preview)) return null;
  return (
    <section className="section" aria-labelledby="updates-heading">
      <h2 className="section-label" id="updates-heading">
        Updates
      </h2>
      <div className="group">
        <div className="row">
          <span className="row-label">
            <span>Update from a file</span>
            <small role="status">{note}</small>
          </span>
          <button
            disabled={busy || !view?.qualified}
            onClick={() => void act({ kind: "stage_offline" })}
          >
            Choose file…
          </button>
        </div>
      </div>
      {error && (
        <p role="alert" className="footnote">
          {error}
        </p>
      )}
      {preview && (
        <>
          <p className="footnote">
            Version {preview.version} · {preview.phase.replaceAll("_", " ")}
          </p>
          <p className="footnote">
            Your current version and data are kept so you can go back.
          </p>
        </>
      )}
      {preview?.phase === "staged" && (
        <button
          disabled={busy || !view?.qualified}
          onClick={() =>
            void act({ kind: "prepare_checkpoint", token: preview.token })
          }
        >
          Back up, then continue
        </button>
      )}
      {preview?.phase === "checkpointed" && (
        <button
          disabled={busy || !view?.qualified}
          onClick={() => void act({ kind: "apply", token: preview.token })}
        >
          Install and restart
        </button>
      )}
      {preview &&
        ["applying", "awaiting_health", "healthy", "recovering"].includes(
          preview.phase,
        ) && (
          <button
            disabled={busy || !view?.qualified}
            onClick={() => void act({ kind: "recover", token: preview.token })}
          >
            Go back to the previous version
          </button>
        )}
      {canCancel && (
        <button onClick={() => void act({ kind: "cancel" })}>
          Cancel update
        </button>
      )}
    </section>
  );
}
