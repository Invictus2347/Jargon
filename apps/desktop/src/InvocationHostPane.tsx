import { useCallback, useEffect, useRef, useState } from "react";
import { useSessionKey } from "./useSessionKey";
import { supersede } from "./supersede";
import { listen } from "@tauri-apps/api/event";
import type {
  DictationSnapshot,
  InvocationHostCommand,
  InvocationHostView,
} from "./generated/contracts";
import { invocationCommand, preparationCommand } from "./ipc";
import { InvocationPane } from "./InvocationPane";
import { Icon } from "./Icons";
export function InvocationHostPane({
  snapshot,
  privacyEpoch,
  busy,
}: {
  snapshot: DictationSnapshot;
  privacyEpoch: number;
  busy: boolean;
}) {
  const [host, setHost] = useState<InvocationHostView | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [model, setModel] = useState("");
  const [accountConsent, setAccountConsent] = useState(false);
  const [scopeConsent, setScopeConsent] = useState(false);
  const epoch = useRef(0);
  const session = snapshot.session;
  const identity = session
    ? `${session.session_id}:${session.generation}:${session.revision_id}`
    : "";
  const visibleBinding = useRef({ identity, privacyEpoch });
  const renderBinding = useRef({ identity, privacyEpoch });
  renderBinding.current = { identity, privacyEpoch };
  const disconnected = useRef(false);
  const key = useSessionKey(session);
  const current = useCallback(
    (token: number) =>
      token === epoch.current &&
      renderBinding.current.identity === identity &&
      renderBinding.current.privacyEpoch === privacyEpoch,
    [identity, privacyEpoch],
  );
  const matches = useCallback(
    (view: InvocationHostView) =>
      !!key &&
      view.session.session_id === key.session_id &&
      view.session.generation === key.generation &&
      view.session.revision_id === key.revision_id,
    [key],
  );
  useEffect(() => {
    visibleBinding.current = { identity, privacyEpoch };
    const token = ++epoch.current;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    disconnected.current = false;
    if (key) {
      void listen<InvocationHostView>("invocation-status-v1", ({ payload }) => {
        if (
          disposed ||
          renderBinding.current.identity !== identity ||
          renderBinding.current.privacyEpoch !== privacyEpoch ||
          !matches(payload)
        )
          return;
        // Disconnect hides old content immediately, even if its native event
        // was queued before the disconnect command reached the authority lock.
        if (
          disconnected.current &&
          (payload.skill_review ||
            payload.invocation.review ||
            payload.invocation.receipt)
        )
          return;
        ++epoch.current;
        setHost(payload);
        setPending(false);
        setError("");
        if (!payload.skill_review) {
          setAccountConsent(false);
          setScopeConsent(false);
        }
      })
        .then((stop) => {
          if (disposed) stop();
          else unlisten = stop;
        })
        .catch(() => {});
    }
    setHost(null);
    setError("");
    setPending(false);
    setAccountConsent(false);
    setScopeConsent(false);
    if (key)
      void invocationCommand({ kind: "get", session: key })
        .then((v) => {
          if (current(token) && matches(v)) setHost(v);
        })
        .catch(() => {});
    return () => {
      disposed = true;
      unlisten?.();
      supersede(epoch);
    };
  }, [identity, privacyEpoch, key, current, matches]);
  const running =
    !!host?.invocation.receipt &&
    ["checking", "submitted", "awaiting_approval"].includes(
      host.invocation.receipt.phase,
    );
  useEffect(() => {
    if (!running || !key) return;
    let disposed = false;
    let inFlight = false;
    const timer = window.setInterval(() => {
      if (inFlight) return;
      inFlight = true;
      const token = epoch.current;
      void invocationCommand({ kind: "get", session: key })
        .then((v) => {
          if (!disposed && current(token) && matches(v)) setHost(v);
        })
        .catch(() => {})
        .finally(() => {
          inFlight = false;
        });
    }, 700);
    return () => {
      disposed = true;
      window.clearInterval(timer);
    };
  }, [running, identity, privacyEpoch, key, current, matches]);
  function clearReviewedAuthority() {
    setHost((value) =>
      value
        ? {
            ...value,
            skill_review: null,
            invocation: { review: null, receipt: null },
          }
        : null,
    );
    setAccountConsent(false);
    setScopeConsent(false);
  }
  async function act(command: InvocationHostCommand) {
    const token = ++epoch.current;
    setPending(true);
    setError("");
    disconnected.current = command.kind === "disconnect";
    if (
      ["create_profile", "choose_executable", "confirm_skill"].includes(
        command.kind,
      )
    ) {
      clearReviewedAuthority();
    }
    if (command.kind === "disconnect") {
      setHost(null);
      setAccountConsent(false);
      setScopeConsent(false);
    }
    try {
      const value = await invocationCommand(command);
      if (current(token) && matches(value)) setHost(value);
    } catch (e) {
      if (current(token)) setError(String(e));
    } finally {
      if (current(token)) setPending(false);
    }
  }
  async function reviewSkill() {
    if (!session) return;
    const token = ++epoch.current;
    disconnected.current = false;
    clearReviewedAuthority();
    setPending(true);
    setError("");
    try {
      const prepared = await preparationCommand({ kind: "get", session });
      if (!current(token)) return;
      if (!prepared.plan)
        throw new Error(
          "Choose and prepare a skill in the capability section first.",
        );
      const value = await invocationCommand({
        kind: "review_skill",
        session,
        plan_hash: prepared.plan.hash,
        model: model.trim(),
      });
      if (current(token) && matches(value)) setHost(value);
    } catch (e) {
      if (current(token)) setError(String(e));
    } finally {
      if (current(token)) setPending(false);
    }
  }
  if (
    !session ||
    visibleBinding.current.identity !== identity ||
    visibleBinding.current.privacyEpoch !== privacyEpoch
  )
    return null;
  return (
    <div className="ctx-pane">
      <details className="row-expander">
        <summary
          className="row with-icon"
          title="A separate personal ChatGPT login and a reviewed, self-contained skill are required. This isolated destination does not inherit your normal Codex tools or project settings. Model usage may apply. Copy and Insert remain separate."
        >
          <span className="row-icon">
            <Icon name="terminal" />
          </span>
          <span className="row-label">
            <span>Codex skill destination</span>
            <small>
              {host?.skill_review
                ? "Skill under review"
                : host?.profile_path && host.executable_selected
                  ? "Profile ready"
                  : "Optional · experimental"}
            </small>
          </span>
          <span className="row-control" />
        </summary>
        <div
          className="disclosure-body ctx-detail"
          role="group"
          aria-labelledby="invocation-setup-heading"
        >
          <h3 id="invocation-setup-heading">Codex skill destination</h3>
          <p>
            Needs a separate personal ChatGPT login and a reviewed,
            self-contained skill. Model usage may apply.
          </p>
          <fieldset disabled={busy || pending || running}>
            <legend>Destination setup</legend>
            <div className="actions">
              <button
                onClick={() => void act({ kind: "create_profile", session })}
              >
                Set up isolated profile
              </button>
              <button
                onClick={() => void act({ kind: "choose_executable", session })}
              >
                Choose installed Codex 0.153.4
              </button>
            </div>
            <p role="status">
              {host?.executable_selected
                ? "Executable selected; its version is checked during discovery."
                : "No executable selected."}
            </p>
            {host?.profile_path && (
              <div>
                <p title="Jargon does not copy your existing login or open a login automatically.">
                  For a separate login, set CODEX_HOME to this folder in
                  Terminal, then run the selected Codex executable with the
                  login command.
                </p>
                <pre aria-label="Isolated Codex profile">
                  {host.profile_path}
                </pre>
              </div>
            )}
            <label>
              <span>Model ID for the next skill review</span>
              <input
                value={model}
                onChange={(e) => {
                  setModel(e.target.value);
                  setAccountConsent(false);
                  setScopeConsent(false);
                }}
                placeholder="Select the model you intend to use"
              />
            </label>
            <div className="actions">
              <button
                disabled={
                  !model.trim() ||
                  !host?.profile_path ||
                  !host?.executable_selected
                }
                onClick={() => void reviewSkill()}
              >
                Review prepared skill
              </button>
            </div>
          </fieldset>
          {host?.skill_review && (
            <fieldset disabled={busy || pending || running}>
              <legend>Review the exact skill file</legend>
              <p>
                {host.skill_review.name} · {host.skill_review.model}
              </p>
              <p>{host.skill_review.source}</p>
              <pre aria-label="Exact skill instructions">
                {host.skill_review.body}
              </pre>
              <p title="Read-only execution does not limit filesystem reads to the original project. Unsupported permission requests are denied.">
                Only this file is copied into the isolated profile. Scripts,
                assets and project context are excluded.
              </p>
              <label className="inline">
                <input
                  type="checkbox"
                  className="check"
                  checked={scopeConsent}
                  onChange={(e) => setScopeConsent(e.target.checked)}
                />
                I reviewed this self-contained skill and accept the disclosed
                read-only scope.
              </label>
              <label className="inline">
                <input
                  type="checkbox"
                  className="check"
                  checked={accountConsent}
                  onChange={(e) => setAccountConsent(e.target.checked)}
                />
                Allow Codex to inspect this profile's personal-account and skill
                metadata. This does not start a model task.
              </label>
              <div className="actions">
                <button
                  disabled={!scopeConsent || !accountConsent}
                  onClick={() =>
                    void act({
                      kind: "confirm_skill",
                      session,
                      review_id: host.skill_review!.id,
                      allow_personal_account_use: accountConsent,
                      allow_read_only_scope: scopeConsent,
                    })
                  }
                >
                  Confirm review and check destination
                </button>
              </div>
            </fieldset>
          )}
          {host?.notice && <p role="status">{host.notice}</p>}
          {host && (
            <InvocationPane
              view={host.invocation}
              privacyEpoch={privacyEpoch}
              canRun={!busy && !pending}
              onRun={(plan_id) => act({ kind: "run", session, plan_id })}
              onCancel={(operation_id) =>
                act({ kind: "cancel", session, operation_id })
              }
              onDecision={(operation_id, request_id) =>
                act({
                  kind: "deny_approval",
                  session,
                  operation_id,
                  request_id,
                })
              }
            />
          )}
          <div className="actions">
            <button
              className="quiet"
              title="Disconnect keeps the separate profile and login on this Mac. A submitted task may already have effects; cancellation cannot promise rollback."
              onClick={() => void act({ kind: "disconnect", session })}
            >
              Disconnect and cancel pending handoff
            </button>
          </div>
        </div>
      </details>
      {error && (
        <div className="ctx-detail">
          <p role="alert">{error}</p>
        </div>
      )}
    </div>
  );
}
