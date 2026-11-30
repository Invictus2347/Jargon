import "./JargonPanes.css";
import {
  CONSENT_TITLE,
  PROVIDER_BLURBS,
  consentCopy,
  type PanelProviderId,
} from "./providerPanel";

/**
 * The one-time permission for the Prompt and Command hotkeys to send text to a
 * remote model. Plain words: what is sent, what happens without it, how to undo.
 */
export function HotkeyConsentCard({
  id,
  granted,
  busy,
  onChange,
}: {
  id: PanelProviderId;
  granted: boolean;
  busy: boolean;
  onChange: (allowed: boolean) => void | Promise<void>;
}) {
  const name = PROVIDER_BLURBS[id].name;
  return (
    <section className="section" aria-labelledby={`hotkey-consent-${id}`}>
      <div className="group">
        <div className="row">
          <span className="row-label">
            <span id={`hotkey-consent-${id}`}>{CONSENT_TITLE}</span>
            <small role="status">
              {granted
                ? `On: hotkeys send to ${name} without waiting for Send.`
                : `Off: hotkeys wait for your Send in Jargon before using ${name}.`}
            </small>
          </span>
          <span className="row-control">
            <button
              type="button"
              className={granted ? "quiet" : "primary"}
              disabled={busy}
              onClick={() => void onChange(!granted)}
            >
              {granted ? "Turn off" : "Allow"}
            </button>
          </span>
        </div>
      </div>
      <ul className="footnote consent-copy">
        {consentCopy(id).map((line) => (
          <li key={line}>{line}</li>
        ))}
      </ul>
    </section>
  );
}
