import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import {
  DirectApiSettings,
  type DirectApiSettingsProps,
  type DirectSnapshot,
} from "./DirectApiSettings";
interface OpenRouterRouteDisclosure {
  routePolicyRevision: number;
  intermediary: string;
  downstreamProvider: string;
  providerSlug: string;
  canonicalModel: string;
  allowFallbacks: boolean;
  dataCollection: string;
  guaranteedRegion: string | null;
  zeroRetentionQualified: boolean;
}
export interface OpenRouterSnapshot {
  connection: DirectSnapshot & {
    routeDisclosure: OpenRouterRouteDisclosure | null;
  };
  routeMetadata: {
    checkedAtUnixMs: number | null;
    available: boolean | null;
    imageAvailable: boolean | null;
    error: string | null;
  };
}
interface OpenRouterSettingsProps
  extends Omit<DirectApiSettingsProps, "snapshot" | "provider"> {
  snapshot: OpenRouterSnapshot | null;
  onCheckRoute: () => Promise<void>;
  connectionDisabled?: boolean;
  policyRequiresZdr?: boolean;
  policyRequiresExactRegion?: boolean;
}
export function OpenRouterSettings(props: OpenRouterSettingsProps) {
  const epoch = useRef(0);
  useEffect(() => {
    ++epoch.current;
    return () => {
      supersede(epoch);
    };
  }, []);
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const incompatible =
    props.policyRequiresZdr || props.policyRequiresExactRegion;
  async function act(action: () => Promise<void>) {
    const token = epoch.current;
    setPending(true);
    setFailure(null);
    try {
      await action();
    } catch {
      if (token === epoch.current)
        setFailure(
          "Could not check the route. Nothing else was chosen for you.",
        );
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  const snapshot = props.snapshot;
  const available = snapshot?.routeMetadata.available;
  return (
    <DirectApiSettings
      {...props}
      snapshot={snapshot?.connection ?? null}
      busy={props.busy || pending || incompatible}
      extraDetails={
        <>
          {props.extraDetails}
          <div className="group">
            <div className="row">
              <span className="row-label">
                <span>Route to OpenAI</span>
                <small role="status" aria-live="polite">
                  {pending
                    ? "Checking…"
                    : available === true
                      ? "Checked. No fallback providers"
                      : available === false
                        ? "Not verified. Sending is blocked."
                        : "Not checked yet"}
                </small>
              </span>
              <button
                type="button"
                className="quiet"
                disabled={Boolean(
                  props.busy || pending || incompatible || !snapshot,
                )}
                onClick={() => {
                  void act(props.onCheckRoute);
                }}
              >
                Check
              </button>
            </div>
          </div>
          {incompatible && (
            <p role="alert" className="composition-error">
              Your privacy settings rule out this route.
            </p>
          )}
          {failure && (
            <p role="alert" className="composition-error">
              {failure}
            </p>
          )}
        </>
      }
      provider={{
        name: "OpenRouter",
        origin: "https://openrouter.ai",
        pricingUrl: snapshot
          ? `https://openrouter.ai/${snapshot.connection.model}`
          : "https://openrouter.ai/models",
        dataUrl: "https://openrouter.ai/docs/guides/privacy/data-collection",
        termsUrl: "https://openrouter.ai/terms",
        dataNotice:
          "Your text passes through OpenRouter to OpenAI. Neither zero retention nor a region is guaranteed.",
      }}
    />
  );
}
