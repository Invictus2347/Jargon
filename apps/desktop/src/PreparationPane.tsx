import { setVisibleInterval } from "./visibleInterval";
import { supersede } from "./supersede";
import { useCallback, useEffect, useRef, useState } from "react";
import type {
  DictationSnapshot,
  PreparationCommand,
  PreparationMode,
  PreparationView,
} from "./generated/contracts";
import { preparationCommand } from "./ipc";
import { CapabilityRegistryPane } from "./CapabilityRegistryPane";
import { Icon } from "./Icons";
import { sameOutputSession } from "./insertion-ipc";
interface Props {
  snapshot: DictationSnapshot;
  visible: boolean;
  busy: boolean;
  literal: boolean;
}
export function PreparationPane(props: Props) {
  const [view, setView] = useState<PreparationView | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState("");
  const [args, setArgs] = useState<Record<string, string>>({});
  const current = useRef(props);
  current.current = props;
  const epoch = useRef(0);
  const operation = useRef(0);
  const withholding = useRef(false);
  const accept = useCallback((next: PreparationView) => {
    if (
      !current.current.visible ||
      !sameOutputSession(current.current.snapshot.session, next.session)
    )
      return;
    const safe = withholding.current ? { ...next, plan: null } : next;
    setView((old) =>
      old &&
      sameOutputSession(old.session, next.session) &&
      old.sequence > next.sequence
        ? old
        : safe,
    );
  }, []);
  const get = useCallback(async () => {
    const token = epoch.current;
    const request = operation.current;
    const session = current.current.snapshot.session;
    if (!session || !current.current.visible) return;
    try {
      const next = await preparationCommand({ kind: "get", session });
      if (token === epoch.current && request === operation.current)
        accept(next);
    } catch (failure) {
      if (token === epoch.current) setError(String(failure));
    }
  }, [accept]);
  useEffect(() => {
    const token = ++epoch.current;
    withholding.current = false;
    setView(null);
    setSelected("");
    setArgs({});
    setError(null);
    setPending(false);
    if (!props.visible) return;
    void get();
    const timer = setVisibleInterval(() => {
      if (token === epoch.current) void get();
    }, 1000);
    return () => {
      supersede(epoch);
      timer();
    };
  }, [
    props.visible,
    props.literal,
    props.snapshot.session?.session_id,
    props.snapshot.session?.generation,
    props.snapshot.session?.revision_id,
    get,
  ]);
  async function act(command: PreparationCommand) {
    const token = epoch.current;
    const request = ++operation.current;
    setPending(true);
    setError(null);
    withholding.current = true;
    setView((old) => (old ? { ...old, plan: null } : null));
    try {
      const next = await preparationCommand(command);
      if (
        token === epoch.current &&
        request === operation.current &&
        current.current.visible
      ) {
        withholding.current = false;
        accept(next);
      }
    } catch (failure) {
      if (token === epoch.current) {
        setError(String(failure));
        void get();
      }
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  if (!props.visible || !props.snapshot.session) return null;
  const session = props.snapshot.session;
  const active = view && sameOutputSession(session, view.session) ? view : null;
  const candidate = active?.candidates.find((c) => c.id === selected);
  const disabled = props.busy || pending || props.literal;
  return (
    <div
      className="ctx-pane"
      role="group"
      aria-label="Destination capability preparation"
    >
      <div
        className="row with-icon"
        title="Choose how to use your scoped registry. This control is independent of rewrite level. Preparing or copying a prompt never runs it."
      >
        <span className="row-icon">
          <Icon name="jargon" />
        </span>
        <span className="row-label">
          <span>Capability preparation</span>
          <small>
            {props.literal
              ? "Literal mode leaves it off"
              : "Choose a skill to review its context; preparation never runs it"}
          </small>
        </span>
        <span className="row-control">
          <select
            aria-label="Capability preparation"
            disabled={disabled}
            value={active?.mode ?? "off"}
            onChange={(event) => {
              setSelected("");
              setArgs({});
              void act({
                kind: "set_mode",
                session,
                mode: event.target.value as PreparationMode,
              });
            }}
          >
            <option value="off">Off</option>
            <option value="suggest">Suggest</option>
            <option value="auto_prepare">Auto-prepare</option>
          </select>
        </span>
      </div>
      {!props.literal && (
        <details className="ctx-detail">
          <summary>Choose a destination and personal skill source</summary>
          <p>
            Open a saved destination here, enable personal skill names if
            wanted, then refresh preparation below. The catalog remains active
            while you review and copy on this page.
          </p>
          <CapabilityRegistryPane
            visible={props.visible}
            privacyEpoch={session.generation}
          />
        </details>
      )}
      {(active?.notice || (active && active.mode !== "off") || error) && (
        <div className="ctx-detail">
          {active && <p role="status">{active.notice}</p>}
          {active && active.mode !== "off" && (
            <>
              <button
                disabled={disabled}
                onClick={() => void act({ kind: "refresh", session })}
              >
                Refresh from active registry
              </button>
              {active.scope && (
                <p>
                  Destination account: {active.scope.account_scope} · version{" "}
                  {active.scope.app_version}
                </p>
              )}
              {active.candidates.length > 0 && (
                <>
                  <label className="inline">
                    Choose capability{" "}
                    <select
                      aria-label="Choose capability"
                      disabled={disabled}
                      value={selected}
                      onChange={(event) => {
                        setSelected(event.target.value);
                        setArgs({});
                      }}
                    >
                      <option value="">Choose an entry…</option>
                      {active.candidates.map((c) => (
                        <option key={c.id} value={c.id}>
                          {c.name} · {c.source}
                        </option>
                      ))}
                    </select>
                  </label>
                  {candidate && (
                    <>
                      <p>{candidate.description}</p>
                      {candidate.arguments.map((field) => (
                        <label key={field.name}>
                          {field.name}
                          {field.required ? " (required)" : " (optional)"}
                          <input
                            disabled={disabled}
                            maxLength={1024}
                            value={args[field.name] ?? ""}
                            onChange={(event) =>
                              setArgs((old) => ({
                                ...old,
                                [field.name]: event.target.value,
                              }))
                            }
                            aria-label={field.name}
                          />
                          {field.description && (
                            <small>{field.description}</small>
                          )}
                        </label>
                      ))}
                      <button
                        disabled={
                          disabled ||
                          candidate.arguments.some(
                            (f) => f.required && !args[f.name]?.trim(),
                          )
                        }
                        onClick={() =>
                          void act({
                            kind: "choose",
                            session,
                            capability_id: candidate.id,
                            arguments_json: JSON.stringify(args),
                          })
                        }
                      >
                        Review preparation
                      </button>
                      <details>
                        <summary>Registry source</summary>
                        <p>{candidate.source}</p>
                      </details>
                    </>
                  )}
                </>
              )}
              {active.plan && (
                <div>
                  <h4>
                    {active.plan.status === "plain_text_fallback"
                      ? "Plain prompt — capability not attached"
                      : "Reviewed prompt and selected context — Copy only"}
                  </h4>
                  <p>{active.plan.explanation}</p>
                  <pre tabIndex={0} aria-label="Final prepared request">
                    {active.plan.rendered_text}
                  </pre>
                  {Object.keys(active.plan.arguments).length > 0 && (
                    <details>
                      <summary>Reviewed argument bindings</summary>
                      <pre>
                        {JSON.stringify(active.plan.arguments, null, 2)}
                      </pre>
                      <p>
                        These values are metadata. In the plain-text fallback,
                        provide them manually in the destination.
                      </p>
                    </details>
                  )}
                  <details>
                    <summary>Preparation sources</summary>
                    <p>{active.plan.source}</p>
                    <p>Review reference: {active.plan.hash}</p>
                  </details>
                  <button
                    disabled={disabled}
                    onClick={() =>
                      void act({
                        kind: "copy",
                        session,
                        plan_hash: active.plan!.hash,
                      })
                    }
                  >
                    Copy reviewed prompt
                  </button>
                  {active.phrase_version && (
                    <button
                      disabled={disabled}
                      onClick={() =>
                        void act({
                          kind: "bind_phrase",
                          session,
                          plan_hash: active.plan!.hash,
                        })
                      }
                    >
                      Save this binding for this exact code phrase
                    </button>
                  )}
                </div>
              )}
              {active.binding_saved && (
                <button
                  disabled={disabled}
                  onClick={() => void act({ kind: "unbind_phrase", session })}
                >
                  Remove code-phrase binding
                </button>
              )}
              <button
                disabled={pending}
                onClick={() => void act({ kind: "clear", session })}
              >
                Turn preparation off
              </button>
            </>
          )}
          {error && <p role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}
