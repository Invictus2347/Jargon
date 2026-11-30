import { useEffect, useState } from "react";
import type { Preferences } from "./generated/contracts";
import { useReadyProviders } from "./FirstRunRewrite";
import { activeCli, savedCli, savedDefault } from "./providers-default";
import { savedAskEachTime, saveAskEachTime } from "./firstRunLogic";
import {
  CONSENT_TITLE,
  consentSummary,
  OWN_TOOL_INLINE,
  destinationName,
  hotkeyConsent,
  sendsOffMac,
  type PanelProviderId,
} from "./providerPanel";

const store = (() => {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
})();

/**
 * First-run version of the "Let the hotkeys send your text" permission, asked
 * as one question the moment a remote text model is connected: send what you
 * say when you let go of the Prompt key, or ask each time. Never shown for a
 * model that runs on this Mac. Nothing is allowed until the user clicks Allow;
 * the saved flag is the same one Settings shows.
 *
 * With `skipIfAnswered` it is the last-step reminder: it stays away once the
 * user chose "Ask me each time".
 */
export function FirstRunConsent({
  preferences,
  onSave,
  toolName,
  skipIfAnswered = false,
  onPending,
}: {
  preferences: Preferences | null | undefined;
  onSave?: (patch: Partial<Preferences>) => Promise<void> | void;
  /** The installed tool's own name, when the connected model is that tool. */
  toolName?: string;
  skipIfAnswered?: boolean;
  /** Reports whether the card is showing with sending still off. */
  onPending?: (pending: boolean) => void;
}) {
  const { ready } = useReadyProviders(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [ask, setAsk] = useState(() => savedAskEachTime(store));
  // The CLI route's permission belongs to the tool in use, not to the route.
  const [cliId, setCliId] = useState<string | null>(null);
  useEffect(() => {
    void activeCli().then((id) => setCliId(id ?? savedCli()));
  }, []);
  const saved = savedDefault();
  const id: PanelProviderId | null =
    saved && ready?.[saved] ? (saved as PanelProviderId) : null;
  const consent =
    id && sendsOffMac(id) && preferences && onSave
      ? hotkeyConsent(
          id,
          (preferences.auto_send ?? {}) as Partial<Record<string, boolean>>,
          cliId,
        )
      : null;
  const key = consent?.key ?? null;
  const granted = !!consent?.granted;
  const shown = !!key && !(skipIfAnswered && ask && !granted);
  const pending = shown && !granted;
  useEffect(() => onPending?.(pending), [onPending, pending]);
  if (!id || !shown || !key || !preferences || !onSave) return null;
  const name =
    id === "claude" ? (toolName ?? OWN_TOOL_INLINE) : destinationName(id);
  const choose = async (allowed: boolean) => {
    setBusy(true);
    setError("");
    try {
      await onSave({ auto_send: { ...preferences.auto_send, [key]: allowed } });
      saveAskEachTime(store, !allowed);
      setAsk(!allowed);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="fr-card fr-send" role="group" aria-label={CONSENT_TITLE}>
      <p>
        <strong>
          Send what you say to {name} when you let go of the Prompt key?
        </strong>
      </p>
      <div className="fr-send-choices">
        <button
          className={granted ? "fr-choice" : "fr-cta"}
          aria-pressed={granted}
          disabled={busy}
          onClick={() => void (granted || choose(true))}
        >
          {granted ? "Allowed ✓" : "Allow"}
        </button>
        <button
          className="fr-choice"
          aria-pressed={!granted && ask}
          disabled={busy}
          onClick={() => void choose(false)}
        >
          Ask me each time
        </button>
      </div>
      <p className="fr-send-note" role="status">
        {consentSummary(name, granted)}
      </p>
      {error && (
        <p role="alert" className="fr-error">
          {error}
        </p>
      )}
    </div>
  );
}
