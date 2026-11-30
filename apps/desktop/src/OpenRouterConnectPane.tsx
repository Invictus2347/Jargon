import { useState } from "react";
import { SwitchConfirm } from "./features/routeAssign";
export type OpenRouterConnectState = {
  phase: "idle" | "waiting" | "connected" | "cancelled" | "expired" | "error";
  accountId: string | null;
  error: string | null;
};
export function OpenRouterConnectPane({
  state,
  busy,
  onConnect,
  onCancel,
  onDisconnect,
  replaces,
}: {
  state: OpenRouterConnectState;
  busy: boolean;
  onConnect: () => void;
  onCancel: () => void;
  onDisconnect: () => void;
  /** The model Prompt and Command use now, when signing in would replace it. */
  replaces?: string | null;
}) {
  const [confirming, setConfirming] = useState(false);
  const waiting = state.phase === "waiting";
  return (
    <div className="group" aria-label="Sign in with your browser">
      <div className="row">
        <span className="row-label">
          <span>Sign in with your browser</span>
          {waiting && <small role="status">Waiting for your browser…</small>}
          {state.phase === "connected" && (
            <small role="status">
              Connected{state.accountId ? ` as ${state.accountId}` : ""}
            </small>
          )}
          {state.phase === "cancelled" && (
            <small role="status">
              Cancelled. Check your keys at OpenRouter.
            </small>
          )}
          {state.phase === "expired" && (
            <small role="status">Timed out. Try again.</small>
          )}
          {state.phase === "error" && (
            <small role="alert">
              {state.error ?? "Could not connect. Try again."}
            </small>
          )}
          {state.phase === "idle" && <small>Creates a key for you</small>}
        </span>
        <span className="row-control">
          {state.phase === "connected" && (
            <button
              type="button"
              className="quiet"
              disabled={busy}
              onClick={onDisconnect}
            >
              Disconnect
            </button>
          )}
          {waiting ? (
            <button type="button" onClick={onCancel}>
              Cancel
            </button>
          ) : (
            <button
              type="button"
              disabled={busy || confirming}
              onClick={() => (replaces ? setConfirming(true) : onConnect())}
            >
              {state.phase === "connected" ? "Sign in again" : "Sign in"}
            </button>
          )}
        </span>
      </div>
      {confirming && replaces && (
        <SwitchConfirm
          from={replaces}
          to="OpenRouter"
          busy={busy}
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            onConnect();
          }}
        />
      )}
    </div>
  );
}
