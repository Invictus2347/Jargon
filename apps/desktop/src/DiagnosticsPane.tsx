import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import { diagnosticsCommand } from "./ipc";
import type {
  DiagnosticsCommand,
  DiagnosticsSnapshot,
} from "./generated/contracts";
export function DiagnosticsPane({ privacyEpoch }: { privacyEpoch: number }) {
  const [snapshot, setSnapshot] = useState<DiagnosticsSnapshot | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState(false);
  const epoch = useRef(0);
  useEffect(() => {
    const token = ++epoch.current;
    setSnapshot(null);
    setError("");
    setSaved(false);
    setPending(false);
    void diagnosticsCommand({ kind: "get" })
      .then((value) => {
        if (token === epoch.current) setSnapshot(value);
      })
      .catch((e: unknown) => {
        if (token === epoch.current) setError(String(e));
      });
    return () => {
      supersede(epoch);
    };
  }, [privacyEpoch]);
  async function act(command: DiagnosticsCommand) {
    if (pending) return;
    const token = epoch.current;
    setPending(true);
    setError("");
    setSaved(false);
    try {
      const next = await diagnosticsCommand(command);
      if (token !== epoch.current) return;
      setSnapshot(next);
      if (command.kind === "confirm") setSaved(true);
    } catch (e) {
      if (token === epoch.current) setError(String(e));
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  const preview = snapshot?.preview;
  return (
    <section aria-label="Private diagnostics">
      <div className="group">
        <label
          className="row"
          title="Local operational codes, timings and version numbers only. No recordings, text, images, window titles, URLs, keys or target fingerprints. Kept for up to seven days and at most 10 MiB. Nothing is uploaded automatically."
        >
          <span className="row-label">
            <span>Local diagnostics</span>
            <small>Error codes and timings, never your words</small>
          </span>
          <input
            type="checkbox"
            checked={!!snapshot?.enabled}
            disabled={pending || !snapshot}
            onChange={() =>
              snapshot &&
              void act({ kind: "set_enabled", enabled: !snapshot.enabled })
            }
          />
        </label>
        <div className="row">
          <span className="row-label">
            <span>Saved events</span>
            <small>
              {snapshot
                ? `${snapshot.event_count} ${snapshot.event_count === 1 ? "event" : "events"} · `
                : ""}
              Kept 7 days. Nothing is uploaded.
            </small>
          </span>
          <span className="row-control">
            <button
              type="button"
              disabled={pending || !snapshot}
              onClick={() => void act({ kind: "clear" })}
            >
              Clear
            </button>
            <button
              type="button"
              disabled={pending || !snapshot || snapshot.storage_error}
              onClick={() => void act({ kind: "prepare" })}
            >
              Export…
            </button>
          </span>
        </div>
      </div>
      {error && (
        <p role="alert" className="footnote">
          {error}
        </p>
      )}
      {saved && (
        <p role="status" className="footnote">
          Saved. Nothing was sent.
        </p>
      )}
      {snapshot && (
        <>
          {snapshot.storage_error && (
            <p role="alert" className="footnote">
              Diagnostics storage is unavailable. Clear diagnostics before
              turning them on again.
            </p>
          )}
          {preview && (
            <section aria-label="Exact diagnostics export">
              <p>
                Review every field below. This frozen bundle contains{" "}
                {preview.bytes} bytes and expires after five minutes.
              </p>
              <pre tabIndex={0} aria-label="Exact export JSON">
                {preview.exact_json}
              </pre>
              <p>Destination: {preview.destination ?? "Not selected"}</p>
              <button
                type="button"
                disabled={pending}
                onClick={() =>
                  void act({
                    kind: "choose_destination",
                    preview_id: preview.id,
                  })
                }
              >
                Choose export destination
              </button>
              {preview.destination_id && (
                <button
                  type="button"
                  disabled={pending}
                  onClick={() =>
                    void act({
                      kind: "confirm",
                      preview_id: preview.id,
                      destination_id: preview.destination_id!,
                    })
                  }
                >
                  Save this exact bundle to this destination
                </button>
              )}
              <button
                type="button"
                disabled={pending}
                onClick={() => void act({ kind: "cancel" })}
              >
                Cancel export
              </button>
            </section>
          )}
          {snapshot.recipes.length > 0 && (
            <>
              {" "}
              <details className="editor-more">
                <summary title="Use the random request ID beside an event when discussing that failure. Do not add private content to a support report unless you separately choose to share it.">
                  Support checks
                </summary>
                <ul>
                  {snapshot.recipes.map((recipe) => (
                    <li key={recipe.outcome}>
                      <strong>{recipe.outcome.replaceAll("_", " ")}</strong>:{" "}
                      {recipe.instruction}
                    </li>
                  ))}
                </ul>
              </details>
            </>
          )}
        </>
      )}
    </section>
  );
}
