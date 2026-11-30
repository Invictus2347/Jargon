import { setVisibleInterval } from "./visibleInterval";
import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import type { DictationSnapshot } from "./generated/contracts";
import { sameOutputSession } from "./insertion-ipc";
import { dictate } from "./dictation-ipc";
import {
  contextCommand,
  contextEvent,
  type ContextHostCommand,
  type ContextHostView,
  type ContextKind,
} from "./context-ipc";
import { ContextSource } from "./ContextSource";

/** What the pane tells the user about each kind's grant and menu bar actions. */
const guidance: Record<
  ContextKind,
  {
    capture: string;
    refresh: string;
    access: string;
    revoke: string;
    allow: string;
  }
> = {
  selection: {
    capture:
      "Select text in another app, then choose ‘Include selected text as context’ from the Jargon menu bar icon.",
    // A selection refresh reads whatever is selected now, so it starts the same way.
    refresh:
      "Select text in another app, then choose ‘Include selected text as context’ from the Jargon menu bar icon.",
    access: "Selected text access",
    revoke: "Revoke selected-text access",
    allow: "Allow selected text for this connection",
  },
  window: {
    capture:
      "Click into the window you want read, then choose ‘Include focused visible text as context’ from the Jargon menu bar icon.",
    refresh:
      "Click back into the same window, then choose ‘Refresh focused visible text context’ from the Jargon menu bar icon.",
    access: "Focused visible text access",
    revoke: "Revoke window-text access",
    allow: "Allow focused visible text for this connection",
  },
};

export interface ContextPaneProps {
  snapshot: DictationSnapshot;
  modeAllowsContext: boolean;
  visible: boolean;
  busy: boolean;
  onSnapshot: (snapshot: DictationSnapshot) => void;
  onEdit: () => void;
}
/** Native command replies supply every grant, source and inclusion claim. */
export function ContextPane(props: ContextPaneProps & { kind: ContextKind }) {
  const { kind } = props;
  const say = guidance[kind];
  const [view, setView] = useState<ContextHostView | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState("");
  const current = useRef(props);
  current.current = props;
  const epoch = useRef(0);
  const withholding = useRef(false);
  const accept = useCallback((next: ContextHostView) => {
    if (
      !current.current.visible ||
      !current.current.modeAllowsContext ||
      !sameOutputSession(current.current.snapshot.session, next.context.session)
    )
      return;
    const safe = withholding.current
      ? {
          ...next,
          context: {
            ...next.context,
            preview: null,
            phase: "unavailable" as const,
            error_message:
              "Context text is hidden until a new approved capture. Retry the change or omit it.",
          },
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
  const refresh = useCallback(async () => {
    const token = epoch.current;
    const session = current.current.snapshot.session;
    if (
      !session ||
      !current.current.visible ||
      !current.current.modeAllowsContext
    )
      return;
    try {
      const next = await contextCommand(kind, { kind: "get", session });
      if (token === epoch.current) accept(next);
    } catch (failure) {
      if (token === epoch.current) setError(String(failure));
    }
  }, [accept, kind]);
  useEffect(() => {
    const token = ++epoch.current;
    withholding.current = false;
    setView(null);
    setError(null);
    setNotice("");
    setPending(false);
    if (!props.visible || !props.modeAllowsContext) return;
    let disposed = false;
    let release: (() => void) | undefined;
    void listen<ContextHostView>(contextEvent[kind], ({ payload }) => {
      if (!disposed && token === epoch.current) accept(payload);
    })
      .then((stop) => {
        if (disposed) stop();
        else release = stop;
      })
      .catch((failure) => {
        if (!disposed) setError(String(failure));
      });
    void refresh();
    const timer = setVisibleInterval(() => void refresh(), 1000);
    return () => {
      disposed = true;
      epoch.current += 1;
      release?.();
      timer();
    };
  }, [
    props.snapshot.session?.session_id,
    props.snapshot.session?.generation,
    props.snapshot.session?.revision_id,
    props.visible,
    props.modeAllowsContext,
    kind,
    accept,
    refresh,
  ]);
  async function act(command: ContextHostCommand) {
    const token = epoch.current;
    setPending(true);
    setError(null);
    // A delayed read cannot restore plaintext after the user starts revocation.
    withholding.current = true;
    setView((old) =>
      old
        ? {
            ...old,
            context: {
              ...old.context,
              preview: null,
              phase: "unavailable",
              error_message:
                "Waiting for the context change. Retry if it fails.",
            },
          }
        : null,
    );
    try {
      await contextCommand(kind, command);
      if (token !== epoch.current || !current.current.visible) return;
      const snapshot = await dictate({ kind: "snapshot" });
      if (token === epoch.current && current.current.visible) {
        current.current.onSnapshot(snapshot);
        void refresh();
      }
    } catch (failure) {
      if (token === epoch.current) {
        setError(String(failure));
        void refresh();
      }
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  const active =
    view && sameOutputSession(props.snapshot.session, view.context.session)
      ? view
      : null;
  if (!props.visible || !props.snapshot.session) return null;
  const consentNote = active?.connection
    ? `${say.access} is separate from ordinary rewriting. It lets Jargon include the previewed text in requests to ${active.connection.model} at ${active.connection.origin} (${active.connection.route.replaceAll("_", " ")}).`
    : undefined;
  const consent =
    props.modeAllowsContext && active?.connection ? (
      <>
        {active.consent_granted ? (
          <button
            className="quiet"
            aria-label={say.revoke}
            title={consentNote}
            disabled={props.busy || pending}
            onClick={() =>
              void act({ kind: "revoke", session: props.snapshot.session! })
            }
          >
            Revoke
          </button>
        ) : (
          <button
            aria-label={say.allow}
            title={consentNote}
            disabled={props.busy || pending}
            onClick={() =>
              void act({
                kind: "grant",
                session: props.snapshot.session!,
                connection: active.connection!,
              })
            }
          >
            Allow
          </button>
        )}
      </>
    ) : null;
  return (
    <div className="ctx-pane">
      <ContextSource
        kind={kind}
        consent={consent}
        session={props.snapshot.session}
        view={active?.context ?? null}
        visible={props.visible}
        modeAllowsContext={props.modeAllowsContext}
        captureAvailable={
          !!active?.consent_granted && !!active.source_qualified
        }
        busy={props.busy || pending}
        unavailableReason={
          active?.unavailable_reason ??
          "Off until you approve the rewriting connection."
        }
        onCapture={() => setNotice(say.capture)}
        onRefresh={() => setNotice(say.refresh)}
        onOmit={(session) =>
          void act({ kind: "context", command: { kind: "omit", session } })
        }
        onEditDraft={props.onEdit}
        onRequestStatus={() => void refresh()}
      />
      {(notice || error) && (
        <div className="ctx-detail">
          {notice && <p role="status">{notice}</p>}
          {error && <p role="alert">{error}</p>}
        </div>
      )}
    </div>
  );
}
