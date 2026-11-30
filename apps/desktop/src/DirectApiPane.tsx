import { setVisibleInterval } from "./visibleInterval";
import { supersede } from "./supersede";
import { useEffect, useRef, useState } from "react";
import {
  directCommand as command,
  type DirectCommand,
  type DirectHostStatus,
} from "./directIpc";
import { listen } from "@tauri-apps/api/event";
import { DirectApiSettings } from "./DirectApiSettings";
import { testConnection } from "./connectionTest";
export function DirectApiPane({ busy }: { busy: boolean }) {
  const [state, setState] = useState<DirectHostStatus | null>(null);
  const [pending, setPending] = useState(false);
  const [readError, setReadError] = useState("");
  const lifecycle = useRef(0);
  useEffect(() => {
    const epoch = ++lifecycle.current;
    let disposed = false;
    const refresh = () =>
      void command({ kind: "status" })
        .then((v) => {
          if (!disposed) {
            setState(v);
            setReadError("");
          }
        })
        .catch((failure) => {
          if (!disposed) setReadError(String(failure));
        });
    const stop = listen<DirectHostStatus>("direct-status-v1", ({ payload }) => {
      if (!disposed) setState(payload);
    });
    refresh();
    const timer = setVisibleInterval(refresh, 1000);
    return () => {
      disposed = true;
      supersede(lifecycle, epoch);
      timer();
      void stop.then((fn) => fn());
    };
  }, []);
  async function act(value: DirectCommand) {
    const epoch = lifecycle.current;
    const current = () => lifecycle.current === epoch;
    setPending(true);
    try {
      const result = await command(value);
      if (current()) setState(result);
    } finally {
      if (current()) {
        setPending(false);
        void command({ kind: "status" })
          .then((result) => {
            if (current()) setState(result);
          })
          .catch((failure) => {
            if (current()) setReadError(String(failure));
          });
      }
    }
  }
  const restorable = Boolean(
    state?.profileAvailable && !state.snapshot?.credentialStored,
  );
  return (
    <div className="pane">
      <DirectApiSettings
        snapshot={state?.snapshot ?? null}
        preview={null}
        error={state?.error}
        busy={busy || pending}
        routeId="openai"
        selected={Boolean(state?.selected && state.enabled)}
        onSelect={() => act({ kind: "select" })}
        onRestore={restorable ? () => act({ kind: "restore_key" }) : undefined}
        onSetKey={(key) => act({ kind: "set_key", key })}
        onGrantConsent={(classes) => act({ kind: "grant_consent", classes })}
        onRevokeConsent={() => act({ kind: "revoke_consent" })}
        onDisconnect={() => act({ kind: "disconnect" })}
        onCancel={() => act({ kind: "cancel" })}
        onTestConnection={() => testConnection("direct_ipc")}
        onDispatch={() =>
          Promise.reject(
            new Error("Prepare and send from the current Compose session."),
          )
        }
      />
      {readError && (
        <p role="alert" className="composition-error">
          {readError}
        </p>
      )}
    </div>
  );
}
