import { useRef, useState } from "react";
import {
  describeConnectionTest,
  describeConnectionTestFailure,
  type ConnectionTestResult,
  type ConnectionTestView,
} from "../connectionTest";

/**
 * "Test connection" row: one tiny real request with the selected model, shown as
 * the provider answered. `scope` names what the result is for (model and key);
 * when it changes, an old result is no longer shown as if it applied.
 */
export function TestConnection({
  run,
  disabled,
  scope,
  hint = "Sends a few tokens with your key to check the key and model",
}: {
  run: () => Promise<ConnectionTestResult>;
  disabled: boolean;
  scope: string;
  /** Shown before a test is run: what the button will do. */
  hint?: string;
}) {
  const [running, setRunning] = useState(false);
  const [shown, setShown] = useState<{
    scope: string;
    view: ConnectionTestView;
  } | null>(null);
  const attempt = useRef(0);
  const click = async () => {
    const mine = ++attempt.current;
    setRunning(true);
    setShown(null);
    let view: ConnectionTestView;
    try {
      view = describeConnectionTest(await run());
    } catch (failure) {
      view = { tone: "error", text: describeConnectionTestFailure(failure) };
    }
    if (attempt.current === mine) {
      setShown({ scope, view });
      setRunning(false);
    }
  };
  const current = shown && shown.scope === scope ? shown.view : null;
  return (
    <div className="row">
      <span className="row-label">
        <span>Test connection</span>
        <small
          role={current?.tone === "error" ? "alert" : "status"}
          aria-live="polite"
          className={
            current?.tone === "error" ? "composition-error" : undefined
          }
        >
          {running ? "Sending one tiny request…" : (current?.text ?? hint)}
        </small>
      </span>
      <span className="row-control">
        <button
          type="button"
          disabled={disabled || running}
          onClick={() => void click()}
        >
          {running ? "Testing…" : "Test connection"}
        </button>
      </span>
    </div>
  );
}
