import { setVisibleInterval } from "./visibleInterval";
import { supersede } from "./supersede";
import { useCallback, useEffect, useRef, useState } from "react";
import type {
  DictationSnapshot,
  ReplyCommand,
  ReplyHostView,
  ReplySourceKind,
} from "./generated/contracts";
import { replyCommand } from "./ipc";
import { sameOutputSession } from "./insertion-ipc";
import { Icon } from "./Icons";
interface Props {
  snapshot: DictationSnapshot;
  visible: boolean;
  busy: boolean;
  onSnapshot: (snapshot: DictationSnapshot) => void;
  onCompose: () => void;
}
export function ReplyPane(props: Props) {
  const [view, setView] = useState<ReplyHostView | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [manual, setManual] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [kind, setKind] = useState<ReplySourceKind>("unknown");
  const [custom, setCustom] = useState("");
  const [range, setRange] = useState<{ start: number; end: number } | null>(
    null,
  );
  const current = useRef(props);
  current.current = props;
  const epoch = useRef(0);
  const operation = useRef(0);
  const withheld = useRef(false);
  const accept = useCallback((next: ReplyHostView) => {
    if (
      !current.current.visible ||
      !sameOutputSession(current.current.snapshot.session, next.context.session)
    )
      return;
    const safe = withheld.current
      ? {
          ...next,
          context: { ...next.context, source: null, custom_stance: null },
        }
      : next;
    setView((old) =>
      old &&
      sameOutputSession(old.context.session, next.context.session) &&
      old.context.sequence > next.context.sequence
        ? old
        : safe,
    );
  }, []);
  const get = useCallback(async () => {
    const token = epoch.current;
    const op = operation.current;
    const session = current.current.snapshot.session;
    if (!session || !current.current.visible) return;
    try {
      const next = await replyCommand({ kind: "get", session });
      if (token === epoch.current && op === operation.current) accept(next);
    } catch (failure) {
      if (token === epoch.current && op === operation.current)
        setError(String(failure));
    }
  }, [accept]);
  useEffect(() => {
    const token = ++epoch.current;
    withheld.current = false;
    setView(null);
    setError(null);
    setPending(false);
    setRange(null);
    setCustom("");
    setManual("");
    setConfirmed(false);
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
    props.snapshot.session?.session_id,
    props.snapshot.session?.generation,
    props.snapshot.session?.revision_id,
    get,
  ]);
  async function act(command: ReplyCommand) {
    const token = epoch.current;
    const op = ++operation.current;
    setPending(true);
    setError(null);
    withheld.current = true;
    setView((old) =>
      old
        ? {
            ...old,
            context: { ...old.context, source: null, custom_stance: null },
          }
        : null,
    );
    try {
      const next = await replyCommand(command);
      if (
        token === epoch.current &&
        op === operation.current &&
        current.current.visible
      ) {
        current.current.onSnapshot(next.snapshot);
        withheld.current = false;
        if (
          sameOutputSession(
            current.current.snapshot.session,
            next.context.session,
          )
        )
          accept(next);
      }
    } catch (failure) {
      if (token === epoch.current && op === operation.current) {
        setError(String(failure));
        void get();
      }
    } finally {
      if (token === epoch.current && op === operation.current)
        setPending(false);
    }
  }
  if (!props.visible || !props.snapshot.session) return null;
  const session = props.snapshot.session;
  const active =
    view && sameOutputSession(session, view.context.session) ? view : null;
  const source = active?.context.source;
  const disabled = props.busy || pending;
  const stateText = !active
    ? "Off"
    : {
        off: "Off",
        choose_source: "Choose a source message",
        choose_stance: "Choose your response",
        ready: "Ready to draft",
        expired: "Source expired",
        unavailable: "Unavailable",
      }[active.context.phase];
  const connectionNote = active?.connection
    ? `Source processing: ${active.connection.model} at ${active.connection.origin} (${active.connection.route.replaceAll("_", " ")}). This is separate source-message consent.`
    : undefined;
  return (
    <div className="ctx-pane">
      <details className="row-expander">
        <summary
          className="row with-icon"
          title="Original is your request. Source message is evidence. Your response choice supplies the stance. Nothing sends a message."
        >
          <span className="row-icon">
            <Icon name="history" />
          </span>
          <span className="row-label">
            <span>Reply to a message</span>
            <small
              className={
                active?.context.phase === "ready"
                  ? "status-text positive"
                  : undefined
              }
            >
              {stateText}
            </small>
          </span>
          <span className="row-control" />
        </summary>
        <div
          className="disclosure-body ctx-detail"
          role="group"
          aria-label="Grounded reply"
        >
          <details>
            <summary>Original request</summary>
            <pre>
              {props.snapshot.original ??
                "No completed instruction is available."}
            </pre>
          </details>
          {!active?.native_source_available && (
            <p>
              Browser and Gmail capture is not available yet. Paste one message
              below. No mailbox is read.
            </p>
          )}
          {active?.connection && (
            <>
              <p title={connectionNote}>
                Source processing: {active.connection.model} at{" "}
                {active.connection.origin}
              </p>
              <div className="actions">
                {active.consent_granted ? (
                  <button
                    disabled={disabled}
                    onClick={() => void act({ kind: "revoke", session })}
                  >
                    Revoke reply-source access
                  </button>
                ) : (
                  <button
                    disabled={disabled}
                    onClick={() =>
                      void act({
                        kind: "grant",
                        session,
                        connection: active.connection!,
                      })
                    }
                  >
                    Allow reply-source text for this connection
                  </button>
                )}
              </div>
            </>
          )}
          {!active?.connection && (
            <p>
              Choose a rewriting connection before including a source message.
            </p>
          )}
          <label>
            Source message to provide explicitly
            <textarea
              aria-label="Message to provide"
              maxLength={16384}
              value={manual}
              onChange={(event) => {
                setManual(event.target.value);
                setConfirmed(false);
              }}
              disabled={disabled}
            />
          </label>
          <label className="inline">
            Source type{" "}
            <select
              value={kind}
              disabled={disabled}
              onChange={(event) =>
                setKind(event.target.value as ReplySourceKind)
              }
            >
              <option value="unknown">Unknown</option>
              <option value="email">Email</option>
              <option value="message">Message</option>
              <option value="chat">Chat</option>
              <option value="document">Document</option>
            </select>
          </label>
          <label className="inline">
            <input
              type="checkbox"
              className="check"
              checked={confirmed}
              disabled={disabled}
              onChange={(event) => setConfirmed(event.target.checked)}
            />
            This is one current message; I have excluded older quoted messages.
          </label>
          <div className="actions">
            <button
              disabled={
                disabled ||
                !active?.consent_granted ||
                !confirmed ||
                !manual.trim()
              }
              onClick={() =>
                void act({
                  kind: "set_manual_source",
                  session,
                  text: manual,
                  source_kind: kind,
                  confirmed_single_message: confirmed,
                })
              }
            >
              Use this source in a new revision
            </button>
          </div>
          {active && <p role="status">{active.context.notice}</p>}
          {source && (
            <>
              <h4>Source message</h4>
              <p>
                {source.label} ·{" "}
                {source.method === "reply_manual"
                  ? "Provided by you"
                  : "Native Accessibility snapshot"}{" "}
                · captured {Math.floor(source.age_ms / 1000)} seconds ago;
                expires after 30 seconds.
              </p>
              <textarea
                aria-label="Captured source message"
                readOnly
                value={source.text}
                onSelect={(event) => {
                  const element = event.currentTarget;
                  const encoder = new TextEncoder();
                  setRange({
                    start: encoder.encode(
                      source.text.slice(0, element.selectionStart),
                    ).length,
                    end: encoder.encode(
                      source.text.slice(0, element.selectionEnd),
                    ).length,
                  });
                }}
              />
              {source.chosen_start === null && (
                <div className="actions">
                  <button
                    disabled={disabled || !range || range.start === range.end}
                    onClick={() =>
                      range &&
                      void act({
                        kind: "choose_span",
                        session,
                        start: range.start,
                        end: range.end,
                      })
                    }
                  >
                    Use only the selected current message
                  </button>
                </div>
              )}
              {source.chosen_start !== null && (
                <>
                  <p>
                    Choose your response. The source cannot decide availability,
                    recipients or personal facts.
                  </p>
                  <div className="actions">
                    <button
                      disabled={disabled}
                      onClick={() =>
                        void act({
                          kind: "set_stance",
                          session,
                          stance: "accept",
                          custom: null,
                        })
                      }
                    >
                      Accept
                    </button>
                    <button
                      disabled={disabled}
                      onClick={() =>
                        void act({
                          kind: "set_stance",
                          session,
                          stance: "decline",
                          custom: null,
                        })
                      }
                    >
                      Decline
                    </button>
                    <button
                      disabled={disabled}
                      onClick={() =>
                        void act({
                          kind: "set_stance",
                          session,
                          stance: "noncommittal",
                          custom: null,
                        })
                      }
                    >
                      Thank them without deciding
                    </button>
                  </div>
                  <label>
                    Another response instruction
                    <input
                      value={custom}
                      maxLength={2048}
                      disabled={disabled}
                      onChange={(event) => setCustom(event.target.value)}
                    />
                  </label>
                  <div className="actions">
                    <button
                      disabled={disabled || !custom.trim()}
                      onClick={() =>
                        void act({
                          kind: "set_stance",
                          session,
                          stance: "custom",
                          custom,
                        })
                      }
                    >
                      Use my response instruction
                    </button>
                  </div>
                </>
              )}
            </>
          )}
          {active?.context.phase === "ready" && (
            <>
              <p>
                Selected response: {active.context.stance}
                {active.context.custom_stance
                  ? `: ${active.context.custom_stance}`
                  : ""}
                . Reply drafting uses Fluent writing and your chosen style.
              </p>
              <div className="actions">
                <button disabled={disabled} onClick={props.onCompose}>
                  Draft a reply for review
                </button>
              </div>
              <p title="Copy only until a fresh, thread-aware destination proof is available. This never sends.">
                Copy only. This never sends.
              </p>
            </>
          )}
          {active && active.context.phase !== "off" && (
            <div className="actions">
              <button
                disabled={pending}
                onClick={() => void act({ kind: "omit", session })}
              >
                Continue without source in a new revision
              </button>
            </div>
          )}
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
