import { useId, useState, type ReactNode } from "react";
import { USE_FOR_MODES, sendingRule } from "./providerPanel";
import { SwitchConfirm } from "./features/routeAssign";
import "./Composition.css";

/** The whole provider page at a glance: one key field, one button, one privacy line. */
export function ConnectCard({
  label = "API key",
  status,
  provider,
  rewriter,
  connected,
  busy,
  error,
  onConnect,
  onUseSaved,
  onUseForRewriting,
  replaces,
  test,
}: {
  label?: string;
  status: string;
  /** Provider name, for the privacy line. */
  provider: string;
  /** Whether this provider is the one rewriting right now. */
  rewriter: boolean;
  connected: boolean;
  busy: boolean;
  error?: string | null;
  onConnect: (key: string) => Promise<void> | void;
  /** Offered only when a key is saved in Keychain but not loaded yet. */
  onUseSaved?: () => Promise<void> | void;
  /** Offered when connected but another provider is the rewriter. */
  onUseForRewriting?: () => Promise<void> | void;
  /**
   * The model Prompt and Command use now, when saving this key would replace
   * one the user chose. The key is only saved after the user confirms.
   */
  replaces?: string | null;
  /** The "Test connection" row, shown while connected (not hidden in Details). */
  test?: ReactNode;
}) {
  const id = useId();
  const [key, setKey] = useState("");
  // Which action waits for "Connect and switch": saving the typed key, or
  // loading the key already in Keychain.
  const [confirming, setConfirming] = useState<"key" | "saved" | null>(null);
  const save = () => {
    const value = key;
    const saved = confirming === "saved";
    setKey("");
    setConfirming(null);
    if (saved) void onUseSaved?.();
    else void onConnect(value);
  };
  return (
    <div className="section">
      <form
        className="group"
        onSubmit={(event) => {
          event.preventDefault();
          if (!key.trim()) return;
          if (replaces && !confirming) setConfirming("key");
          else save();
        }}
      >
        <div className="row">
          <label className="row-label" htmlFor={`${id}-key`}>
            <span>{label}</span>
            <small role="status" aria-live="polite">
              {status}
            </small>
          </label>
          <span className="row-control">
            {onUseSaved && (
              <button
                type="button"
                className="quiet"
                disabled={busy || !!confirming}
                onClick={() =>
                  replaces ? setConfirming("saved") : void onUseSaved()
                }
              >
                Use saved key
              </button>
            )}
            <input
              className="pane-field"
              id={`${id}-key`}
              type="password"
              value={key}
              placeholder={connected ? "New key" : "Paste your key"}
              onChange={(event) => setKey(event.target.value)}
              autoComplete="off"
              spellCheck={false}
              disabled={busy || !!confirming}
            />
            <button
              type="submit"
              className="primary"
              disabled={!key.trim() || busy || !!confirming}
            >
              {connected ? "Replace" : "Connect"}
            </button>
          </span>
        </div>
        {confirming && replaces && (
          <SwitchConfirm
            from={replaces}
            to={provider}
            busy={busy}
            onConfirm={save}
            onCancel={() => setConfirming(null)}
          />
        )}
        {connected && (
          <div className="row">
            <span className="row-label">
              <span>Prompt and Command</span>
              <small>
                {rewriter ? "Using this model" : "Not using this model"}
              </small>
            </span>
            {!rewriter && onUseForRewriting && (
              <span className="row-control">
                <button
                  type="button"
                  className="primary"
                  disabled={busy}
                  onClick={() => void onUseForRewriting()}
                >
                  {USE_FOR_MODES}
                </button>
              </span>
            )}
          </div>
        )}
        {connected && test}
      </form>
      <p className="footnote">
        {connected
          ? ""
          : replaces
            ? `Prompt and Command use ${replaces} now. Connecting asks before switching. `
            : `Connecting makes ${provider} the model for Prompt and Command. `}
        {sendingRule(provider)} Audio never leaves this Mac.
      </p>
      {error && (
        <p role="alert" className="composition-error">
          {error}
        </p>
      )}
    </div>
  );
}

/** Everything that is not the key: consent, endpoint, key management. Closed by default. */
export function ProviderDetails({ children }: { children: ReactNode }) {
  return (
    <details className="row-disclosure section provider-details">
      <summary>Details</summary>
      <div className="disclosure-body">{children}</div>
    </details>
  );
}
