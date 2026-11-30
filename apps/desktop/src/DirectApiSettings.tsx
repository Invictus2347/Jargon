import { useId, useState, type ReactNode } from "react";
import { providerErrorText } from "./providerErrors";
import { friendlyApiModel } from "./modelLabel";
import { ConnectCard, ProviderDetails } from "./ProviderConnect";
import { TestConnection } from "./features/TestConnection";
import type { ConnectionTestResult } from "./connectionTest";
import { TEST_SUPPORT, sharingSwitchNote } from "./providerPanel";
import { saveDefault, type ProviderId } from "./providers-default";
import {
  announceAssigned,
  planAssignment,
  useReplaces,
} from "./features/routeAssign";
import "./Composition.css";
export type DirectDataClass =
  | "request"
  | "preferences"
  | "definitions"
  | "context"
  | "capabilities"
  | "image";
interface DirectConsent {
  revision: number;
  profileId: string;
  profileRevision: number;
  origin: string;
  model: string;
  classes: DirectDataClass[];
}
export interface DirectSnapshot {
  profileId: string;
  origin: string;
  model: string;
  credentialStored: boolean;
  credentialDeletionPending: boolean;
  consentRevision: number;
  consent: DirectConsent | null;
  inFlight: boolean;
  providerResponseObserved: boolean;
}
interface DirectPayloadPreview {
  previewId: string;
  origin: string;
  model: string;
  consentRevision: number;
  includedClasses: DirectDataClass[];
  wireBytes: number;
  conservativeInputTokens: number;
  reservedOutputTokens: number;
  exactJson: string;
}
export interface DirectFailure {
  code: string;
  requestMayHaveBeenReceived: boolean;
  usageMayHaveBeenCharged: boolean;
}
interface ProviderPresentation {
  name: string;
  origin: string;
  pricingUrl: string;
  dataUrl: string;
  termsUrl: string;
  dataNotice: string;
}
export interface DirectApiSettingsProps {
  provider?: ProviderPresentation;
  snapshot: DirectSnapshot | null;
  preview: DirectPayloadPreview | null;
  error?: DirectFailure | null;
  busy?: boolean;
  onSetKey: (key: string) => Promise<void>;
  onGrantConsent: (classes: DirectDataClass[]) => Promise<void>;
  onRevokeConsent: () => Promise<void>;
  onDisconnect: () => Promise<void>;
  onDispatch: (previewId: string) => Promise<void>;
  onCancel: () => Promise<void>;
  /** Connecting makes this provider the rewriter; undefined when it already is or cannot be chosen here. */
  onSelect?: () => Promise<void>;
  selected?: boolean;
  /** A key is saved in Keychain but not loaded. */
  onRestore?: () => Promise<void>;
  /** Provider-specific rows shown first inside Details. */
  extraDetails?: ReactNode;
  /** One tiny real request with the stored key; omitted where no host supports it. */
  onTestConnection?: () => Promise<ConnectionTestResult>;
  /** Which route this is, so connecting can offer or take over Prompt and Command. */
  routeId?: Extract<ProviderId, "openai" | "openrouter">;
}
const labels: Record<DirectDataClass, string> = {
  image: "Screenshots of your focused window",
  request: "Your text",
  preferences: "Your writing style settings",
  definitions: "Your phrases",
  context: "Selected text and screen text",
  capabilities: "Names of your connected apps",
};
export function DirectApiSettings(props: DirectApiSettingsProps) {
  const id = useId();
  const provider = props.provider ?? {
    name: "OpenAI",
    origin: "https://api.openai.com",
    pricingUrl: "https://openai.com/api/pricing/",
    dataUrl: "https://developers.openai.com/api/docs/guides/your-data",
    termsUrl: "https://openai.com/policies/services-agreement/",
    dataNotice:
      "Jargon asks for no stored response; the provider may still keep abuse-monitoring logs.",
  };
  const [pending, setPending] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);
  const [classes, setClasses] = useState<DirectDataClass[]>([
    "request",
    "preferences",
  ]);
  const busy = pending || props.busy || props.snapshot?.inFlight;
  async function act(action: () => Promise<void>) {
    setPending(true);
    setLocalError(null);
    try {
      await action();
    } catch {
      setLocalError("That did not work. Check the key and try again.");
    } finally {
      setPending(false);
    }
  }
  function toggle(value: DirectDataClass) {
    const next = classes.includes(value)
      ? classes.filter((v) => v !== value)
      : [...classes, value];
    setClasses(next);
    if (props.snapshot?.consent) void act(() => props.onGrantConsent(next));
  }
  const replaces = useReplaces(props.routeId);
  // Read before selecting: only a model nobody chose is taken over, and said so.
  const take = async (finish: () => Promise<void>) => {
    const plan = props.routeId ? await planAssignment() : null;
    const switching = Boolean(props.onSelect && !props.selected);
    if (switching) await props.onSelect!();
    await finish();
    if (switching && props.routeId && plan?.plan === "auto")
      announceAssigned(props.routeId, plan.previous);
  };
  const stored = Boolean(props.snapshot?.credentialStored);
  const status = props.snapshot?.inFlight
    ? "Sending…"
    : props.snapshot?.credentialDeletionPending
      ? "Removing the old key…"
      : stored
        ? "Connected"
        : props.onRestore
          ? "A saved key is in Keychain"
          : "Not connected";
  return (
    <section className="pane" aria-label={`${provider.name} connection`}>
      <ConnectCard
        status={status}
        connected={stored}
        busy={Boolean(busy)}
        provider={provider.name}
        rewriter={Boolean(props.selected)}
        onUseForRewriting={
          props.onSelect
            ? () =>
                act(async () => {
                  await props.onSelect!();
                  if (props.routeId) saveDefault(props.routeId);
                })
            : undefined
        }
        replaces={replaces}
        test={
          props.onTestConnection &&
          stored &&
          props.snapshot && (
            <TestConnection
              run={props.onTestConnection}
              disabled={Boolean(busy)}
              scope={props.snapshot.model}
              hint={
                props.routeId
                  ? TEST_SUPPORT[props.routeId].note
                  : "Sends a few tokens with your key to check the key and model"
              }
            />
          )
        }
        error={props.error ? providerErrorText(props.error.code) : localError}
        onConnect={(value) =>
          act(() =>
            take(async () => {
              await props.onSetKey(value);
              await props.onGrantConsent(classes);
            }),
          )
        }
        onUseSaved={
          props.onRestore
            ? () =>
                act(() =>
                  take(async () => {
                    await props.onRestore!();
                    await props.onGrantConsent(classes);
                  }),
                )
            : undefined
        }
      />
      <ProviderDetails>
        {props.extraDetails}
        <fieldset
          className="group"
          aria-label="Sharing"
          disabled={Boolean(busy) || !stored}
        >
          <label className="row">
            <span className="row-label">
              <span>Share text and writing style</span>
              <small>{sharingSwitchNote(provider.name)}</small>
            </span>
            <input
              type="checkbox"
              checked={Boolean(props.snapshot?.consent)}
              onChange={(event) => {
                void act(
                  event.target.checked
                    ? () => props.onGrantConsent(classes)
                    : props.onRevokeConsent,
                );
              }}
            />
          </label>
        </fieldset>
        <p className="detail-label">Also share</p>
        <fieldset
          className="group"
          aria-label="Also share"
          disabled={Boolean(busy) || !stored || !props.snapshot?.consent}
        >
          {(Object.keys(labels) as DirectDataClass[])
            .filter((value) => value !== "request" && value !== "preferences")
            .map((value) => (
              <label className="row" key={value}>
                <span className="row-label">
                  <span>{labels[value]}</span>
                </span>
                <input
                  type="checkbox"
                  checked={classes.includes(value)}
                  onChange={() => toggle(value)}
                />
              </label>
            ))}
        </fieldset>
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>Model</span>
              <small title={props.snapshot?.model}>
                {props.snapshot?.model
                  ? friendlyApiModel(props.snapshot.model)
                  : "Not connected"}
              </small>
            </span>
            <span className="row-control">
              {props.snapshot?.inFlight && (
                <button
                  type="button"
                  className="quiet"
                  onClick={() => {
                    void props
                      .onCancel()
                      .catch(() =>
                        setLocalError("Could not stop the request."),
                      );
                  }}
                >
                  Stop request
                </button>
              )}
              <button
                type="button"
                className="destructive"
                disabled={
                  !stored &&
                  !props.snapshot?.inFlight &&
                  !props.snapshot?.credentialDeletionPending &&
                  !props.onRestore
                }
                onClick={() => {
                  void act(props.onDisconnect);
                }}
              >
                {props.snapshot?.credentialDeletionPending
                  ? "Retry removing key"
                  : "Remove key"}
              </button>
            </span>
          </div>
        </div>
        <p className="footnote">
          {provider.dataNotice}{" "}
          <span className="pane-links">
            <a href={provider.pricingUrl} target="_blank" rel="noreferrer">
              Pricing
            </a>
            <a href={provider.dataUrl} target="_blank" rel="noreferrer">
              Data controls
            </a>
            <a href={provider.termsUrl} target="_blank" rel="noreferrer">
              Terms
            </a>
          </span>
        </p>
      </ProviderDetails>
      {props.preview && (
        <section className="section" aria-labelledby={`${id}-preview`}>
          <h3 className="section-label" id={`${id}-preview`}>
            Review this request
          </h3>
          <label htmlFor={`${id}-payload`}>Exactly what is sent</label>
          <textarea
            id={`${id}-payload`}
            readOnly
            rows={12}
            value={props.preview.exactJson}
          />
          <button
            className="primary"
            disabled={
              Boolean(busy) ||
              !stored ||
              props.snapshot?.consent?.revision !==
                props.preview.consentRevision
            }
            onClick={() => {
              if (props.preview)
                void act(() => props.onDispatch(props.preview!.previewId));
            }}
          >
            Send
          </button>
        </section>
      )}
    </section>
  );
}
