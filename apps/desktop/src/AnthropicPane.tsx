import { setVisibleInterval } from "./visibleInterval";
import { supersede } from "./supersede";
import { friendlyApiModel } from "./modelLabel";
import { requestModelList } from "./anthropicModels";
import {
  effectiveModel,
  missingModelNote,
  modelOptions,
  optionText,
  type ListedModel,
} from "./modelChoice";
import { testConnection } from "./connectionTest";
import { TestConnection } from "./features/TestConnection";
import { TEST_SUPPORT, sharingSwitchNote } from "./providerPanel";
import { providerErrorText } from "./providerErrors";
import { saveDefault } from "./providers-default";
import {
  announceAssigned,
  planAssignment,
  useReplaces,
} from "./features/routeAssign";
import { ConnectCard, ProviderDetails } from "./ProviderConnect";
import { useEffect, useRef, useState } from "react";
import { call } from "./ipc";
import { listen } from "@tauri-apps/api/event";

type DataClass =
  | "request"
  | "preferences"
  | "definitions"
  | "context"
  | "capabilities"
  | "image";

interface AnthropicStatus {
  snapshot: {
    origin: string;
    model: string;
    credentialStored: boolean;
    credentialDeletionPending: boolean;
    consent: { classes: DataClass[] } | null;
    inFlight: boolean;
    providerResponseObserved: boolean;
  } | null;
  enabled: boolean;
  selected: boolean;
  profileAvailable: boolean;
  defaultModel?: string;
  error: {
    code: string;
    requestMayHaveBeenReceived: boolean;
    usageMayHaveBeenCharged: boolean;
  } | null;
}

type AnthropicCommand =
  | {
      kind:
        | "status"
        | "select"
        | "restore_key"
        | "revoke_consent"
        | "disconnect"
        | "cancel";
    }
  | { kind: "set_key"; key: string }
  | { kind: "set_model"; model: string }
  | { kind: "grant_consent"; classes: DataClass[] };

const optionalClasses: { value: DataClass; label: string }[] = [
  { value: "definitions", label: "Your phrases" },
  { value: "context", label: "Selected text and screen text" },
  { value: "image", label: "Screenshots of your focused window" },
  { value: "capabilities", label: "Names of your connected apps" },
];

function command(value: AnthropicCommand): Promise<AnthropicStatus> {
  return call<AnthropicCommand, AnthropicStatus>("anthropic_ipc", value);
}

export function AnthropicPane({
  busy,
  privacyEpoch,
}: {
  busy: boolean;
  privacyEpoch: number;
}) {
  const [status, setStatus] = useState<AnthropicStatus | null>(null);
  const [optional, setOptional] = useState<DataClass[]>([]);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  // A failed status read, kept apart from command errors and cleared by the next good read.
  const [readError, setReadError] = useState("");
  const [listed, setListed] = useState<ListedModel[] | null>(null);
  const [listing, setListing] = useState(false);
  const [modelChanged, setModelChanged] = useState(false);
  const epoch = useRef(0);
  const reads = useRef(0);
  const actions = useRef(0);

  useEffect(() => {
    const current = ++epoch.current;
    setStatus(null);
    setOptional([]);
    setPending(false);
    setError("");
    setReadError("");
    setListed(null);
    const refresh = () => {
      const sequence = ++reads.current;
      void command({ kind: "status" })
        .then((next) => {
          if (epoch.current === current && reads.current === sequence) {
            setStatus(next);
            setReadError("");
          }
        })
        .catch((failure) => {
          if (epoch.current === current && reads.current === sequence)
            setReadError(String(failure));
        });
    };
    const stop = listen<AnthropicStatus>(
      "anthropic-status-v1",
      ({ payload }) => {
        if (epoch.current === current) {
          ++reads.current;
          setStatus(payload);
        }
      },
    );
    refresh();
    const timer = setVisibleInterval(refresh, 1000);
    return () => {
      supersede(epoch);
      supersede(reads);
      timer();
      void stop.then((release) => release());
    };
  }, [privacyEpoch]);

  async function act(value: AnthropicCommand) {
    const current = epoch.current;
    const action = ++actions.current;
    ++reads.current;
    setPending(true);
    setError("");
    try {
      const next = await command(value);
      if (epoch.current === current && actions.current === action)
        setStatus(next);
      return true;
    } catch (failure) {
      if (epoch.current === current && actions.current === action)
        setError(String(failure));
      return false;
    } finally {
      if (epoch.current === current && actions.current === action) {
        setPending(false);
        const sequence = ++reads.current;
        void command({ kind: "status" })
          .then((next) => {
            if (epoch.current === current && reads.current === sequence) {
              setStatus(next);
              setReadError("");
            }
          })
          .catch((failure) => {
            if (epoch.current === current && reads.current === sequence)
              setReadError(String(failure));
          });
      }
    }
  }

  const snapshot = status?.snapshot;
  const selected = Boolean(status?.selected && status.enabled && snapshot);
  const stored = Boolean(snapshot?.credentialStored);
  const restorable = Boolean(status?.profileAvailable && !stored);
  const unavailable = busy || pending || snapshot?.credentialDeletionPending;
  const providerError = status?.error;
  const grant = (classes: DataClass[]) =>
    act({
      kind: "grant_consent",
      classes: ["request", "preferences", ...classes],
    });
  // Consent was granted for the previous model, so the native side ends it.
  // It is never re-granted here: the user turns sharing on again.
  const chooseModel = async (model: string) => {
    if (await act({ kind: "set_model", model })) setModelChanged(true);
  };
  const defaultModel = status?.defaultModel ?? snapshot?.model ?? "";
  const currentModel = effectiveModel(snapshot?.model, defaultModel);
  // Fetched only when the user asks, and only with a key already stored.
  const loadModels = async () => {
    const current = epoch.current;
    setListing(true);
    setError("");
    try {
      const models = await requestModelList();
      if (epoch.current === current) setListed(models);
    } catch (failure) {
      if (epoch.current === current) setError(String(failure));
    } finally {
      if (epoch.current === current) setListing(false);
    }
  };
  const replaces = useReplaces("anthropic");
  // Read before selecting: only a model nobody chose is taken over, and said so.
  const take = async (finish: () => Promise<boolean | void>) => {
    const { plan, previous } = await planAssignment();
    if (!selected && !(await act({ kind: "select" }))) return;
    if ((await finish()) === false) return;
    if (!selected && plan === "auto") announceAssigned("anthropic", previous);
  };
  const connect = (value: string) =>
    take(async () => {
      if (!(await act({ kind: "set_key", key: value }))) return false;
      await grant(optional);
    });
  const failure =
    error ||
    readError ||
    (providerError
      ? `${providerErrorText(providerError.code)}${
          providerError.requestMayHaveBeenReceived
            ? " The request may have reached Anthropic."
            : ""
        }${providerError.usageMayHaveBeenCharged ? " You may have been charged." : ""}`
      : null);

  return (
    <section className="pane" aria-label="Anthropic connection">
      <ConnectCard
        status={
          snapshot?.inFlight
            ? "Sending…"
            : snapshot?.credentialDeletionPending
              ? "Removing the old key…"
              : stored
                ? "Connected"
                : restorable
                  ? "A saved key is in Keychain"
                  : "Not connected"
        }
        connected={stored}
        busy={Boolean(unavailable)}
        provider="Anthropic"
        rewriter={selected}
        onUseForRewriting={async () => {
          if (await act({ kind: "select" })) saveDefault("anthropic");
        }}
        replaces={replaces}
        test={
          stored &&
          snapshot && (
            <TestConnection
              run={() => testConnection("anthropic_ipc")}
              disabled={Boolean(unavailable)}
              scope={snapshot.model}
              hint={TEST_SUPPORT.anthropic.note}
            />
          )
        }
        error={failure}
        onConnect={connect}
        onUseSaved={
          restorable
            ? () =>
                take(async () => {
                  if (!(await act({ kind: "restore_key" }))) return false;
                  await grant(optional);
                })
            : undefined
        }
      />
      <ProviderDetails>
        <fieldset
          className="group"
          aria-label="Sharing"
          disabled={Boolean(unavailable) || !stored}
        >
          <label className="row">
            <span className="row-label">
              <span>Share text and writing style</span>
              <small>{sharingSwitchNote("Anthropic")}</small>
            </span>
            <input
              type="checkbox"
              checked={Boolean(snapshot?.consent)}
              onChange={(event) =>
                void (event.target.checked
                  ? grant(optional)
                  : act({ kind: "revoke_consent" }))
              }
            />
          </label>
        </fieldset>
        <p className="detail-label">Also share</p>
        <fieldset
          className="group"
          aria-label="Also share"
          disabled={Boolean(unavailable) || !stored || !snapshot?.consent}
        >
          {optionalClasses.map(({ value, label }) => (
            <label className="row" key={value}>
              <span className="row-label">
                <span>{label}</span>
              </span>
              <input
                type="checkbox"
                checked={optional.includes(value)}
                onChange={(event) => {
                  const checked = event.target.checked;
                  const next = checked
                    ? [...optional, value]
                    : optional.filter((entry) => entry !== value);
                  setOptional(next);
                  if (snapshot?.consent) void grant(next);
                }}
              />
            </label>
          ))}
        </fieldset>
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>Model</span>
              <small title={snapshot?.model}>
                {snapshot?.model
                  ? friendlyApiModel(snapshot.model)
                  : "Not chosen"}
                {missingModelNote(listed, currentModel)
                  ? ` · ${missingModelNote(listed, currentModel)}`
                  : ""}
                {modelChanged && !snapshot?.consent
                  ? " · Sharing is off for this model. Turn it on above to use it."
                  : ""}
              </small>
            </span>
            <span className="row-control">
              {stored && !listed && (
                <button
                  type="button"
                  className="quiet"
                  disabled={Boolean(unavailable) || listing}
                  title="Asks Anthropic which models your key can use"
                  onClick={() => void loadModels()}
                >
                  {listing ? "Loading…" : "Change model"}
                </button>
              )}
              {listed && (
                <select
                  aria-label="Model"
                  value={currentModel}
                  disabled={Boolean(unavailable)}
                  onChange={(event) => void chooseModel(event.target.value)}
                >
                  {modelOptions(listed, currentModel, defaultModel).map(
                    (option) => (
                      <option key={option.id} value={option.id}>
                        {optionText(option)}
                      </option>
                    ),
                  )}
                </select>
              )}
              {snapshot?.inFlight && (
                <button
                  type="button"
                  className="quiet"
                  onClick={() => void act({ kind: "cancel" })}
                >
                  Stop request
                </button>
              )}
              <button
                type="button"
                className="destructive"
                disabled={!status?.profileAvailable}
                onClick={() => void act({ kind: "disconnect" })}
              >
                Remove key
              </button>
            </span>
          </div>
        </div>
      </ProviderDetails>
    </section>
  );
}
