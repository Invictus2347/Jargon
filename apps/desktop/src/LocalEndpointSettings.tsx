import { useState } from "react";
import type {
  LocalConnectionInput,
  LocalEndpointSnapshot,
} from "./compositionTypes";
import "./Composition.css";
export type {
  LocalConnectionInput,
  LocalEndpointSnapshot,
} from "./compositionTypes";
interface LocalEndpointSettingsProps {
  snapshot: LocalEndpointSnapshot | null;
  busy?: boolean;
  error?: string | null;
  onConnect: (input: LocalConnectionInput) => Promise<void>;
  onDisconnect: () => Promise<void>;
  onCancel: () => Promise<void>;
}
export function LocalEndpointSettings(props: LocalEndpointSettingsProps) {
  // A server picked from the Ollama / LM Studio block is shown there, not here.
  const saved =
    props.snapshot?.profile?.protocol === "openai"
      ? null
      : props.snapshot?.profile;
  const [origin, setOrigin] = useState(
    saved?.origin ?? "http://127.0.0.1:8080",
  );
  const [model, setModel] = useState(saved?.model ?? "");
  const [outputTokens, setOutputTokens] = useState(saved?.outputTokens ?? 1024);
  const [consent, setConsent] = useState(false);
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const disabled = pending || props.busy || props.snapshot?.probing;
  async function act(action: () => Promise<void>) {
    setPending(true);
    setFailure(null);
    try {
      await action();
    } catch {
      setFailure("Could not connect. Check the address and try again.");
    } finally {
      setPending(false);
    }
  }
  const connected = props.snapshot?.profile && props.snapshot.probe;
  const valid =
    consent &&
    model.trim() &&
    Number.isInteger(outputTokens) &&
    outputTokens >= 1 &&
    outputTokens <= 2048;
  return (
    <section className="pane" aria-labelledby="local-endpoint-heading">
      <form
        className="section"
        onSubmit={(event) => {
          event.preventDefault();
          if (consent && !disabled)
            void act(() =>
              props.onConnect({
                origin,
                model: model.trim(),
                outputTokens,
                consent: true,
              }),
            );
        }}
      >
        <h3 className="section-label" id="local-endpoint-heading">
          Your own model server
        </h3>
        <div className="group">
          <fieldset className="pane-fieldset" disabled={Boolean(disabled)}>
            <label className="row">
              <span className="row-label">
                <span>Server address</span>
              </span>
              <input
                className="pane-field"
                required
                type="url"
                maxLength={256}
                value={origin}
                onChange={(event) => {
                  setOrigin(event.target.value);
                  setConsent(false);
                }}
                placeholder="http://127.0.0.1:8080"
              />
            </label>
            <label className="row">
              <span className="row-label">
                <span>Model name</span>
              </span>
              <input
                className="pane-field"
                required
                maxLength={256}
                value={model}
                onChange={(event) => {
                  setModel(event.target.value);
                  setConsent(false);
                }}
                placeholder="As named on your server"
              />
            </label>
            <label className="row">
              <span className="row-label">
                <span>Reply length limit</span>
                <small>In tokens</small>
              </span>
              <input
                className="pane-field pane-field-short"
                required
                type="number"
                min={1}
                max={2048}
                step={1}
                value={outputTokens}
                onChange={(event) => {
                  setOutputTokens(event.target.valueAsNumber);
                  setConsent(false);
                }}
              />
            </label>
            <label className="row">
              <span className="row-label">
                <span>Send my text to this server</span>
              </span>
              <input
                type="checkbox"
                checked={consent}
                onChange={(event) => setConsent(event.target.checked)}
              />
            </label>
          </fieldset>
          <div className="row pane-actions">
            <span className="row-label">
              <small role="status" aria-live="polite">
                {props.snapshot?.probing
                  ? "Checking…"
                  : connected
                    ? `Connected to ${props.snapshot?.profile?.model}`
                    : "Not connected"}
              </small>
            </span>
            <span className="row-control">
              {props.snapshot?.probing && (
                <button
                  type="button"
                  onClick={() => {
                    void props
                      .onCancel()
                      .catch(() => setFailure("Could not cancel."));
                  }}
                >
                  Cancel
                </button>
              )}
              {connected && (
                <button
                  type="button"
                  className="quiet"
                  disabled={pending}
                  onClick={() => {
                    void act(props.onDisconnect);
                  }}
                >
                  Disconnect
                </button>
              )}
              <button type="submit" className="primary" disabled={!valid}>
                {connected ? "Reconnect" : "Connect"}
              </button>
            </span>
          </div>
        </div>
        <p className="footnote">
          Your text goes to this server. Review what it writes.
        </p>
        {(props.error || failure) && (
          <p className="composition-error" role="alert">
            {props.error || failure}
          </p>
        )}
      </form>
    </section>
  );
}
