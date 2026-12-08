import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { call } from "./ipc";
import { setVisibleInterval } from "./visibleInterval";
import { formatSize } from "./speechModelView";
import {
  DeleteButton,
  InUseBadge,
  ModelName,
  ModelProgress,
} from "./ModelRowParts";
import type {
  MeaningCommand,
  MeaningError,
  MeaningModelStatus,
  MeaningSnapshot,
} from "./generated/contracts";
import "./Composition.css";
import "./ModelRows.css";

function command(value: MeaningCommand): Promise<MeaningSnapshot> {
  return call<MeaningCommand, MeaningSnapshot>("meaning_ipc", value);
}

/** One plain sentence per typed failure the native side reports. */
export function meaningFailure(error: MeaningError): string {
  switch (error.code) {
    case "not_downloaded":
      return "Not downloaded. Download it to use it.";
    case "integrity":
      return "The files are damaged. Delete them and download again.";
    case "download":
    case "timeout":
      return "The download failed. Check your connection and try again.";
    case "disk_space":
    case "disk_full":
      return "Not enough disk space. Free some up and try again.";
    case "model":
      return `It could not be loaded: ${error.detail}.`;
    case "cancelled":
      return "Cancelled. Nothing changed.";
    default:
      return "Term matching is unavailable right now. Try again.";
  }
}

function useMeaningStatus() {
  const [snapshot, setSnapshot] = useState<MeaningSnapshot | null>(null);
  useEffect(() => {
    let disposed = false;
    const refresh = () =>
      void command({ kind: "status" })
        .then((value) => {
          if (!disposed) setSnapshot(value);
        })
        .catch(() => {
          if (!disposed) setSnapshot(null);
        });
    const stop = listen<MeaningSnapshot>("meaning-status-v1", ({ payload }) => {
      if (!disposed) setSnapshot(payload);
    });
    refresh();
    const timer = setVisibleInterval(refresh, 3000);
    return () => {
      disposed = true;
      timer();
      void stop.then((unlisten) => unlisten());
    };
  }, []);
  return [snapshot, setSnapshot] as const;
}

/**
 * Term matching: an optional small model that runs on this Mac and lets
 * Prompt rewrites name the right term of art when the request describes the
 * idea in other words. Off until the user downloads and chooses one.
 */
export function MeaningPane({ busy }: { busy: boolean }) {
  const [snapshot, setSnapshot] = useMeaningStatus();
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const downloading = snapshot?.models.some(
    (m) => m.state.state === "downloading",
  );
  const disabled = busy || pending || !snapshot;
  async function act(value: MeaningCommand): Promise<boolean> {
    setPending(true);
    setFailure(null);
    try {
      setSnapshot(await command(value));
      return true;
    } catch (error) {
      setFailure(String(error));
      return false;
    } finally {
      setPending(false);
    }
  }
  const row = (model: MeaningModelStatus) => {
    const state = model.state;
    const inUse = snapshot?.selected_model_id === model.id;
    const fraction =
      state.state === "downloading" && state.total_bytes
        ? Math.min(1, state.completed_bytes / state.total_bytes)
        : null;
    return (
      <li
        key={model.id}
        className="row model-row"
        data-state={
          state.state === "downloading" || state.state === "loading"
            ? "working"
            : inUse && state.state === "ready"
              ? "active"
              : "idle"
        }
        data-model={model.id}
        aria-label={`${model.name} term matching model`}
      >
        <span className="row-label">
          <ModelName name={model.name} recommended={false} />
          <small title={`${model.license} license`}>
            {formatSize(model.download_bytes)} download, about{" "}
            {formatSize(model.memory_bytes)} in memory
          </small>
          {state.state === "failed" ? (
            <small className="model-error" role="alert">
              {meaningFailure(state.error)}
            </small>
          ) : (
            <small>{model.summary}</small>
          )}
        </span>
        <span className="row-control model-action">
          {state.state === "downloading" ? (
            <>
              <ModelProgress name={model.name} fraction={fraction} />
              <span className="model-working" role="status">
                {fraction === null
                  ? "Downloading"
                  : `${Math.round(fraction * 100)}%`}
              </span>
              <button
                className="quiet"
                onClick={() => void act({ kind: "cancel" })}
              >
                Cancel
              </button>
            </>
          ) : !model.downloaded ? (
            <button
              disabled={disabled || downloading}
              onClick={() => {
                // One click: download, verify, then turn it on.
                void act({ kind: "download", id: model.id }).then(
                  (ok) => ok && act({ kind: "select", id: model.id }),
                );
              }}
            >
              Download
            </button>
          ) : (
            <>
              <DeleteButton
                name={model.name}
                disabled={disabled}
                onDelete={() => void act({ kind: "remove", id: model.id })}
              />
              {state.state === "loading" ? (
                <span className="model-working" role="status">
                  Loading
                </span>
              ) : inUse && state.state === "ready" ? (
                <InUseBadge />
              ) : (
                <button
                  disabled={disabled}
                  onClick={() => void act({ kind: "select", id: model.id })}
                >
                  {inUse ? "Try again" : "Use"}
                </button>
              )}
            </>
          )}
        </span>
      </li>
    );
  };
  return (
    <section className="pane" aria-label="Term matching">
      <div className="section">
        {snapshot && (
          <ul
            className="group model-list"
            role="list"
            aria-label="Term matching models"
          >
            {snapshot.models.map(row)}
          </ul>
        )}
        {snapshot?.selected_model_id && (
          <button
            className="quiet"
            disabled={disabled}
            onClick={() => void act({ kind: "select", id: null })}
          >
            Turn off term matching
          </button>
        )}
        <p className="footnote">
          Term matching recognizes the idea you describe even when you don't use
          the trigger words, so Prompt rewrites name the right term. Runs on
          this Mac. Downloads come from Hugging Face only when you click
          Download.
        </p>
        {failure && (
          <p role="alert" className="composition-error">
            {failure}
          </p>
        )}
      </div>
    </section>
  );
}
