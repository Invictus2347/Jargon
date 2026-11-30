import { useState, type ReactNode } from "react";
import { ProviderDetails } from "./ProviderConnect";
import "./Composition.css";
import { formatSize } from "./speechModelView";
import {
  DeleteButton,
  InUseBadge,
  Meter,
  ModelName,
  ModelProgress,
} from "./ModelRowParts";
import "./ModelRows.css";
export interface BundledModelProfile {
  id: string;
  name: string;
  revision: number;
  downloadBytes: number;
  license: string;
  quantization: string;
  contextTokens: number;
  qualityStatus: string;
  summary: string;
  speedScore: number;
  qualityScore: number;
  recommended: boolean;
}
export interface BundledModelSnapshot {
  schemaVersion: number;
  selectedModelId: string | null;
  loadedModelId: string | null;
  models: {
    id: string;
    installed: boolean;
    verified: boolean;
    error: string | null;
  }[];
  operation: { modelId: string; phase: string } | null;
  resources: {
    peakResidentBytes: number;
    peakPhysicalBytes: number;
    lastPressureLevel: number | null;
    ipEgressPolicy: string;
    sandboxedRuntimeReady: boolean;
  } | null;
  selectionError: string | null;
}
export interface BundledInstallProgress {
  modelId: string;
  phase: string;
  completedBytes: number;
  totalBytes: number;
}
interface BundledModelSettingsProps {
  catalog: BundledModelProfile[];
  snapshot: BundledModelSnapshot | null;
  progress?: BundledInstallProgress | null;
  busy?: boolean;
  /** True when the local model is the route that rewrites right now. */
  routeActive?: boolean;
  error?: string | null;
  /** False where the page already says it once for every model list. */
  privacyNote?: boolean;
  onInstall: (id: string) => Promise<void>;
  onImport: (id: string) => Promise<void>;
  onSelect: (id: string) => Promise<void>;
  onRemove: (id: string) => Promise<void>;
  onLoad: () => Promise<void>;
  onUnload: () => Promise<void>;
  onCancel: () => Promise<void>;
  /** Extra rows shown inside Details, after the memory controls. */
  details?: ReactNode;
}

function operationFailure(error: unknown): string {
  const code = String(error);
  if (/Cancelled/.test(code)) return "Cancelled. Nothing changed.";
  if (/Integrity|NotInstalled/.test(code))
    return "The download is damaged. Delete it and download again.";
  if (/DiskSpace|DiskFull/.test(code))
    return "Not enough disk space. Free some up and try again.";
  if (/MemoryPressure|MemoryMonitorUnavailable/.test(code))
    return "Not enough memory right now. Close a few apps and try again.";
  if (/Timeout|ChildCrashed/.test(code))
    return "The model stopped or took too long. Free its memory and try again.";
  if (/Download/.test(code))
    return "The download failed. Check your connection and try again.";
  if (/Busy|ModelInUse/.test(code))
    return "Jargon is still busy with another model. Wait a few seconds and try again.";
  if (/NoSelection/.test(code)) return "Choose a model first.";
  // A sentence the app wrote itself says more than a generic line would.
  if (/^[A-Z][^:]*[.!?]$/.test(code)) return code;
  const reason = /^Bundled rewrite: (\w+)/.exec(code)?.[1];
  return `The model could not be started${reason ? ` (${reason})` : ""}. Quit and reopen Jargon, then try again.`;
}

const PHASES: Record<string, string> = {
  downloading: "Downloading",
  copying: "Copying",
  verifying: "Verifying",
  extracting: "Unpacking",
  activating: "Finishing",
};
const phaseLabel = (phase: string | undefined) =>
  (phase && PHASES[phase]) || "Preparing";

export function BundledModelSettings(props: BundledModelSettingsProps) {
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const disabled = pending || props.busy || props.snapshot?.operation != null;
  // The model the user just acted on: its row shows work from the click on.
  const [target, setTarget] = useState<string | null>(null);
  async function act(action: () => Promise<void>, id: string | null = null) {
    setPending(true);
    setTarget(id);
    setFailure(null);
    try {
      await action();
    } catch (error) {
      setFailure(operationFailure(error));
    } finally {
      setPending(false);
      setTarget(null);
    }
  }
  const operation = props.snapshot?.operation;
  const memory = operation
    ? `${operation.phase.replaceAll("_", " ")}…`
    : !props.snapshot
      ? "Checking…"
      : props.snapshot.loadedModelId
        ? "In memory"
        : props.snapshot.selectedModelId
          ? "Not in memory yet"
          : "No model chosen";
  return (
    <section className="pane" aria-label="Local model">
      <div className="section">
        {props.catalog.length > 0 && (
          <ul
            className="group model-list"
            role="list"
            aria-label="Local models"
          >
            {props.catalog.map((model) => {
              const state = props.snapshot?.models.find(
                (item) => item.id === model.id,
              );
              const selected = props.snapshot?.selectedModelId === model.id;
              const inUse = selected && props.routeActive !== false;
              const working =
                operation?.modelId === model.id || target === model.id;
              const fraction =
                working &&
                props.progress?.modelId === model.id &&
                props.progress.phase === "downloading" &&
                props.progress.totalBytes
                  ? Math.min(
                      1,
                      props.progress.completedBytes / props.progress.totalBytes,
                    )
                  : null;
              const broken = !!state?.installed && !!state.error;
              return (
                <li
                  key={model.id}
                  className="row model-row"
                  data-state={
                    working ? "working" : inUse && !broken ? "active" : "idle"
                  }
                  data-model={model.id}
                  aria-label={model.name}
                >
                  <span className="row-label">
                    <ModelName
                      name={model.name}
                      recommended={model.recommended}
                    />
                    <small className="model-facts">
                      <span title={`${model.license} license`}>
                        {formatSize(model.downloadBytes)}
                      </span>
                      <Meter label="Speed" value={model.speedScore} />
                      <Meter label="Quality" value={model.qualityScore} />
                      {!state?.installed && !working && !disabled && (
                        <button
                          className="model-import"
                          onClick={() => {
                            void act(() => props.onImport(model.id), model.id);
                          }}
                        >
                          Import file
                        </button>
                      )}
                    </small>
                    {!broken && <small>{model.summary}</small>}
                    {broken && (
                      <small className="model-error" role="alert">
                        Damaged. Delete it and download again.
                      </small>
                    )}
                  </span>
                  <span className="row-control model-action">
                    {working ? (
                      <>
                        <ModelProgress name={model.name} fraction={fraction} />
                        <span className="model-working" role="status">
                          {fraction === null
                            ? phaseLabel(
                                props.progress?.modelId === model.id
                                  ? props.progress.phase
                                  : operation?.phase,
                              )
                            : `${Math.round(fraction * 100)}%`}
                        </span>
                        <button
                          className="quiet"
                          onClick={() => {
                            void props
                              .onCancel()
                              .catch(() => setFailure("Could not cancel."));
                          }}
                        >
                          Cancel
                        </button>
                      </>
                    ) : !state?.installed ? (
                      <button
                        disabled={Boolean(disabled) || !props.snapshot}
                        onClick={() => {
                          void act(() => props.onInstall(model.id), model.id);
                        }}
                      >
                        Download
                      </button>
                    ) : (
                      <>
                        <DeleteButton
                          name={model.name}
                          disabled={
                            Boolean(disabled) ||
                            props.snapshot?.loadedModelId === model.id
                          }
                          onDelete={() => {
                            void act(() => props.onRemove(model.id));
                          }}
                        />
                        {inUse && !broken ? (
                          <InUseBadge />
                        ) : (
                          <button
                            disabled={Boolean(disabled) || !state.verified}
                            onClick={() => {
                              void act(() => props.onSelect(model.id));
                            }}
                          >
                            Use
                          </button>
                        )}
                      </>
                    )}
                  </span>
                </li>
              );
            })}
          </ul>
        )}
        {props.privacyNote !== false && (
          <p className="footnote">
            Runs on this Mac. Nothing leaves your device.
          </p>
        )}
        {(props.error || failure || props.snapshot?.selectionError) && (
          <p role="alert" className="composition-error">
            {(props.error && operationFailure(props.error)) ||
              failure ||
              "Your saved choice is gone. Pick an installed model again."}
          </p>
        )}
      </div>
      <ProviderDetails>
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>Memory</span>
              <small role="status" aria-live="polite">
                {memory}
              </small>
            </span>
            <span className="row-control">
              {disabled ? (
                <button
                  onClick={() => {
                    void props
                      .onCancel()
                      .catch(() => setFailure("Could not cancel."));
                  }}
                >
                  Cancel
                </button>
              ) : props.snapshot?.loadedModelId ? (
                <button
                  onClick={() => {
                    void act(props.onUnload);
                  }}
                >
                  Free memory
                </button>
              ) : (
                <button
                  disabled={!props.snapshot?.selectedModelId}
                  onClick={() => {
                    void act(props.onLoad);
                  }}
                >
                  Load now
                </button>
              )}
            </span>
          </div>
        </div>
        {props.details}
      </ProviderDetails>
    </section>
  );
}
