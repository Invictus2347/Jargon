import { useEffect, useRef, useState } from "react";
import { useLatest } from "./useLatest";
import { supersede } from "./supersede";
import type { InvocationView } from "./generated/contracts";

export function InvocationPane({
  view,
  privacyEpoch,
  canRun = true,
  onRun,
  onCancel,
  onDecision,
}: {
  canRun?: boolean;
  view: InvocationView;
  privacyEpoch: number;
  onRun: (planId: string) => Promise<void>;
  onCancel: (operationId: string) => Promise<void>;
  onDecision: (
    operationId: string,
    requestId: string,
    approve: boolean,
  ) => Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [expired, setExpired] = useState(false);
  const epoch = useRef(0);
  const priorPrivacy = useRef(privacyEpoch);
  const [hiddenPlan, setHiddenPlan] = useState<string | null>(null);
  const [hiddenOperation, setHiddenOperation] = useState<string | null>(null);
  const changed = priorPrivacy.current !== privacyEpoch;
  const receipt = view.receipt;
  // What is on screen when privacy changes; showing new content never re-runs it.
  const shown = useLatest({
    operation: receipt?.operation_id ?? null,
    plan: view.review?.plan_id ?? null,
  });
  useEffect(() => {
    ++epoch.current;
    if (priorPrivacy.current !== privacyEpoch) {
      setHiddenOperation(shown.current.operation);
      setHiddenPlan(shown.current.plan);
    }
    priorPrivacy.current = privacyEpoch;
    setBusy(false);
    setError("");
    return () => {
      supersede(epoch);
    };
  }, [privacyEpoch, shown]);
  const planId = view.review?.plan_id;
  const expiresIn = view.review?.expires_in_ms;
  useEffect(() => {
    setExpired(false);
    if (planId === undefined || expiresIn === undefined) return;
    const timer = window.setTimeout(() => setExpired(true), expiresIn);
    return () => window.clearTimeout(timer);
  }, [planId, expiresIn]);
  const act = (action: () => Promise<void>) => {
    if (busy) return;
    const token = epoch.current;
    setBusy(true);
    setError("");
    void action()
      .catch(() => {
        if (epoch.current === token)
          setError(
            "The action could not be confirmed. Refresh the receipt before trying anything else.",
          );
      })
      .finally(() => {
        if (epoch.current === token) setBusy(false);
      });
  };
  const active =
    receipt &&
    ["checking", "submitted", "awaiting_approval"].includes(receipt.phase);
  const showReceipt =
    receipt && !changed && hiddenOperation !== receipt.operation_id;
  return (
    <section
      className="ctx-subpane"
      aria-label="Authorized Codex skill handoff"
    >
      <h3>Run a reviewed skill in Codex</h3>
      <p>
        Copy and Insert do not run a skill. One reviewed read-only task;
        provider usage may apply.
      </p>
      {view.review && !changed && view.review.plan_id !== hiddenPlan && (
        <>
          <dl>
            <dt>Skill</dt>
            <dd>{view.review.skill_name}</dd>
            <dt>Project</dt>
            <dd>{view.review.project}</dd>
            <dt>Personal account</dt>
            <dd>{view.review.account}</dd>
          </dl>
          <p>{view.review.scope}</p>
          <pre aria-label="Reviewed request">{view.review.request}</pre>
          <div className="actions">
            <button
              className="primary"
              disabled={!canRun || busy || expired || !!active}
              onClick={() => act(() => onRun(view.review!.plan_id))}
            >
              Run this read-only skill
            </button>
          </div>
          {expired && (
            <p role="status">This plan expired. Prepare and review it again.</p>
          )}
        </>
      )}
      {showReceipt && (
        <>
          <p role="status">
            {receipt.phase.replaceAll("_", " ")}: {receipt.notice}
          </p>
          {receipt.thread_id && <p>Destination task: {receipt.thread_id}</p>}
          {receipt.approval && (
            <fieldset disabled={busy}>
              <legend>Destination approval required</legend>
              <p>{receipt.approval.reason}</p>
              <pre>{receipt.approval.command}</pre>
              <p>Working directory: {receipt.approval.cwd}</p>
              <p>
                This Codex version cannot prove the scope of approval. Deny it;
                use Codex directly if broader authority is intended.
              </p>
              <button
                className="destructive"
                onClick={() =>
                  act(() =>
                    onDecision(
                      receipt.operation_id,
                      receipt.approval!.request_id,
                      false,
                    ),
                  )
                }
              >
                Deny action
              </button>
            </fieldset>
          )}
          {active && (
            <div className="actions">
              <button
                disabled={busy}
                onClick={() => act(() => onCancel(receipt.operation_id))}
              >
                Request cancellation
              </button>
            </div>
          )}
          {receipt.phase === "outcome_unknown" && (
            <p>
              Do not repeat this Run. Inspect the destination task; cancellation
              cannot promise rollback.
            </p>
          )}
          {receipt.output && (
            <pre aria-label="Untrusted destination result">
              {receipt.output}
            </pre>
          )}
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
