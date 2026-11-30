import { setVisibleInterval } from "./visibleInterval";
import { supersede } from "./supersede";
import { OpenRouterConnectPane } from "./OpenRouterConnectPane";
import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { OpenRouterSettings } from "./OpenRouterSettings";
import { testConnection } from "./connectionTest";
import type { ProviderId } from "./providers-default";
import {
  announceAssigned,
  planAssignment,
  useReplaces,
} from "./features/routeAssign";
import {
  routerCommand,
  type RouterCommand,
  type RouterHostStatus,
} from "./routerIpc";
export function OpenRouterPane({
  busy,
  privacyEpoch,
}: {
  busy: boolean;
  privacyEpoch: number;
}) {
  const [state, setState] = useState<RouterHostStatus | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  // A failed status read, kept apart from command errors and cleared by the next good read.
  const [readError, setReadError] = useState("");
  const epoch = useRef(0);
  const reads = useRef(0);
  useEffect(() => {
    const token = ++epoch.current;
    setState(null);
    setPending(false);
    setError("");
    setReadError("");
    const refresh = () => {
      const sequence = ++reads.current;
      void routerCommand({ kind: "status" })
        .then((value) => {
          if (token === epoch.current && sequence === reads.current) {
            setState(value);
            setReadError("");
          }
        })
        .catch((failure) => {
          if (token === epoch.current && sequence === reads.current)
            setReadError(String(failure));
        });
    };
    const stop = listen<RouterHostStatus>("router-status-v1", ({ payload }) => {
      if (token === epoch.current) {
        ++reads.current;
        setState(payload);
      }
    });
    refresh();
    const timer = setVisibleInterval(refresh, 1000);
    return () => {
      supersede(epoch);
      timer();
      void stop.then((fn) => fn());
    };
  }, [privacyEpoch]);
  async function act(command: RouterCommand) {
    const token = epoch.current;
    ++reads.current;
    setPending(true);
    setError("");
    try {
      const reply = await routerCommand(command);
      if (token === epoch.current) {
        ++reads.current;
        setState(reply);
      }
    } catch (e) {
      if (token === epoch.current) setError(String(e));
      throw e;
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  const replaces = useReplaces("openrouter");
  // Browser sign-in finishes later; the notice waits for the real "connected".
  const takeover = useRef<{ previous: ProviderId | null } | null>(null);
  const phase = state?.browserConnection?.phase;
  useEffect(() => {
    if (!takeover.current) return;
    if (phase === "connected") {
      announceAssigned("openrouter", takeover.current.previous);
      takeover.current = null;
    } else if (
      phase === "cancelled" ||
      phase === "expired" ||
      phase === "error"
    )
      takeover.current = null;
  }, [phase]);
  const connection = state?.snapshot?.connection;
  const selected = Boolean(state?.selected && state.enabled);
  const restorable = Boolean(
    state?.profileAvailable && !connection?.credentialStored,
  );
  return (
    <div className="pane">
      <OpenRouterSettings
        routeId="openrouter"
        snapshot={state?.snapshot ?? null}
        preview={null}
        error={state?.error}
        busy={busy || pending || state?.browserConnection?.phase === "waiting"}
        selected={selected}
        onSelect={() => act({ kind: "select" })}
        onRestore={restorable ? () => act({ kind: "restore_key" }) : undefined}
        onCheckRoute={() => act({ kind: "check_route" })}
        onSetKey={(key) => act({ kind: "set_key", key })}
        onGrantConsent={(classes) => act({ kind: "grant_consent", classes })}
        onRevokeConsent={() => act({ kind: "revoke_consent" })}
        onDisconnect={() => act({ kind: "disconnect" })}
        onCancel={() => act({ kind: "cancel" })}
        onTestConnection={() => testConnection("router_ipc")}
        onDispatch={() =>
          Promise.reject(
            new Error("Prepare and send from the current Compose session."),
          )
        }
        extraDetails={
          <OpenRouterConnectPane
            state={
              state?.browserConnection ?? {
                phase: "idle",
                accountId: null,
                error: null,
              }
            }
            busy={busy || pending}
            replaces={replaces}
            onConnect={() =>
              void (async () => {
                const { plan, previous } = await planAssignment();
                if (!selected) {
                  await act({ kind: "select" });
                  if (plan === "auto") takeover.current = { previous };
                }
                await act({ kind: "connect_browser" });
              })().catch(() => {})
            }
            onCancel={() =>
              void act({ kind: "cancel_browser" }).catch(() => {})
            }
            onDisconnect={() =>
              void act({ kind: "disconnect" }).catch(() => {})
            }
          />
        }
      />
      {(error || readError) && (
        <p role="alert" className="composition-error">
          {error || readError}
        </p>
      )}
    </div>
  );
}
