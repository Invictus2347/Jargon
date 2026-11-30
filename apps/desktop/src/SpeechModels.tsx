import { useEffect, useState } from "react";
import { visibleModelName } from "./modelLabel";
import type { SpeechModel, SpeechState } from "./dictation-ipc";
import {
  cardState,
  formatSize,
  languageName,
  languageSummary,
  type CardState,
  type Progress,
} from "./speechModelView";
import {
  Close,
  DeleteButton,
  InUseBadge,
  Meter,
  ModelName,
  ModelProgress,
} from "./ModelRowParts";
import "./ModelRows.css";

interface Props {
  speech: SpeechState | null;
  progress: Progress | null;
  /** True from a click until the backend reports the result. */
  busy: boolean;
  /** Dictation in progress: the model is in use and cannot change. */
  locked: boolean;
  onCommand: (kind: string, id?: string) => void | Promise<void>;
}

function ModelRow({
  model,
  state,
  disabled,
  onCommand,
}: {
  model: SpeechModel;
  state: CardState;
  disabled: boolean;
  onCommand: Props["onCommand"];
}) {
  const names = model.languages.map(languageName).join(", ");
  return (
    <li
      className="row model-row"
      data-state={state.kind}
      data-model={model.id}
      aria-label={visibleModelName(model.name)}
    >
      <span className="row-label">
        <ModelName name={model.name} recommended={model.recommended} />
        <small className="model-facts">
          <span title={`${model.summary}. ${names}`}>
            {formatSize(model.downloadBytes)} ·{" "}
            {languageSummary(model.languages)}
          </span>
          <Meter label="Speed" value={model.speedScore} />
          <Meter label="Accuracy" value={model.accuracyScore} />
          {state.kind === "get" && !disabled && (
            <button
              className="model-import"
              onClick={() => void onCommand("import", model.id)}
            >
              Import file
            </button>
          )}
        </small>
        {state.kind === "broken" && (
          <small className="model-error" role="alert">
            Damaged. Delete it and download again.
          </small>
        )}
      </span>
      <span className="row-control model-action">
        {state.kind === "get" && (
          <button
            disabled={disabled}
            onClick={() => void onCommand("download", model.id)}
          >
            Download
          </button>
        )}
        {state.kind === "ready" && (
          <>
            <DeleteButton
              name={visibleModelName(model.name)}
              disabled={disabled}
              onDelete={() => void onCommand("remove", model.id)}
            />
            <button
              disabled={disabled}
              onClick={() => void onCommand("select", model.id)}
            >
              Use
            </button>
          </>
        )}
        {state.kind === "active" && <InUseBadge />}
        {state.kind === "working" && (
          <>
            <ModelProgress name={model.name} fraction={state.fraction} />
            <span className="model-working" role="status">
              {state.label}
            </span>
            <button
              className="model-icon"
              aria-label="Cancel"
              onClick={() => void onCommand("cancel")}
            >
              <Close />
            </button>
          </>
        )}
        {state.kind === "broken" && (
          <DeleteButton
            name={visibleModelName(model.name)}
            disabled={disabled}
            onDelete={() => void onCommand("remove", model.id)}
          />
        )}
      </span>
    </li>
  );
}

/** Handy-style model picker: one click downloads, selects and loads. */
export function SpeechModels({
  speech,
  progress,
  busy,
  locked,
  onCommand,
}: Props) {
  const [target, setTarget] = useState<string | null>(null);
  useEffect(() => {
    if (!busy) setTarget(null);
  }, [busy]);
  if (!speech) return null;
  const operation = speech.status.operation;
  const disabled = busy || !!operation || locked;
  return (
    <>
      <ul className="group model-list" role="list" aria-label="Speech models">
        {speech.catalog.map((model) => (
          <ModelRow
            key={model.id}
            model={model}
            state={cardState(model, speech, progress, operation, target, busy)}
            disabled={disabled}
            onCommand={(kind, id) => {
              if (id && kind !== "remove") setTarget(id);
              return onCommand(kind, id);
            }}
          />
        ))}
      </ul>
      {operation && !locked && (
        <p className="footnote" role="status">
          Finish or cancel the download to switch models.
        </p>
      )}
    </>
  );
}
