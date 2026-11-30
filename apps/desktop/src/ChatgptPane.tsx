import { setVisibleInterval } from "./visibleInterval";
import { useLatest } from "./useLatest";
import { supersede } from "./supersede";
import { useEffect, useRef, useState } from "react";
import { ModalDialog } from "./ModalDialog";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { ProviderDetails } from "./ProviderConnect";
import { TestConnection } from "./features/TestConnection";
import { testChatgptConnection } from "./connectionTest";
import { TEST_SUPPORT, USE_FOR_MODES } from "./providerPanel";
import { saveDefault } from "./providers-default";
import { PlanIndicator } from "./ChatgptPlanStrip";
import {
  APPROVAL_NOTE,
  CHOOSE_MODEL_HINT,
  CONNECTED_NOTE,
  LOCKED_HINT,
  LOCKED_STATUS,
  PREVIEW_NOTE,
  NOTICE_ACTION,
  NOTICE_BODY,
  NOTICE_TITLE,
  OFFER_BODY,
  OFFER_HEADING,
  REAUTH_BODY,
  REAUTH_LABEL,
  REAUTH_STATUS,
  REMOVE_SIGN_IN_LABEL,
  SIGN_IN_LABEL,
  TRY_AGAIN_LABEL,
  UNREADABLE_STATUS,
  needsSignInAgain,
  markNoticeSeen,
  noticeSeen,
  showApprovalNote,
  showFirstSignInNotice,
  showIndicator,
} from "./chatgptPlanUi";

function store(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

interface ChatgptStatus {
  phase: "disconnected" | "signing_in" | "connected";
  connectedAccount: string | null;
  planUsage: boolean;
  selectedModel: string | null;
  selected: boolean;
  error: string | null;
  /** The provider ended the sign-in: the one action is "Sign in again". */
  needsReauth?: boolean;
  /**
   * Whether the saved sign-in could be read. Locked: Keychain is locked or denied
   * access, so the user unlocks it and tries again; nothing is removed. Damaged:
   * signing in replaces it, or it can be removed.
   */
  savedState?: "ok" | "locked" | "damaged";
}

interface ChatgptModel {
  slug: string;
  display_name: string;
  /** The catalog's own input modalities include images; null when it did not say. */
  image_input?: boolean | null;
}

type Action = "status" | "retry" | "connect" | "cancel" | "sign_out" | "select";

function command(action: Action, model?: string) {
  return invoke<ChatgptStatus>("chatgpt_ipc", { action, model });
}

export function ChatgptPane({
  busy,
  privacyEpoch,
}: {
  busy: boolean;
  privacyEpoch: number;
}) {
  const [status, setStatus] = useState<ChatgptStatus | null>(null);
  const latestStatus = useLatest(status);
  const [models, setModels] = useState<ChatgptModel[]>([]);
  const [choice, setChoice] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [seen, setSeen] = useState(() => noticeSeen(store()));
  const epoch = useRef(0);
  const reads = useRef(0);

  useEffect(() => {
    const current = ++epoch.current;
    setStatus(null);
    setModels([]);
    setChoice("");
    setError("");
    const refresh = () => {
      const sequence = ++reads.current;
      void command("status")
        .then((next) => {
          if (epoch.current === current && reads.current === sequence)
            setStatus(next);
        })
        .catch((failure) => {
          if (epoch.current === current && reads.current === sequence)
            setError(String(failure));
        });
    };
    refresh();
    const timer = setVisibleInterval(refresh, 1000);
    return () => {
      supersede(epoch);
      supersede(reads);
      timer();
    };
  }, [privacyEpoch]);

  useEffect(() => {
    if (
      status?.phase !== "connected" ||
      !status.planUsage ||
      status.needsReauth === true
    ) {
      setModels([]);
      setChoice("");
      return;
    }
    const current = epoch.current;
    // The model chosen when this read started, without re-reading on every pick.
    const selected = latestStatus.current?.selectedModel ?? "";
    let cancelled = false;
    void invoke<ChatgptModel[]>("chatgpt_ipc", { action: "models" })
      .then((available) => {
        if (cancelled || epoch.current !== current) return;
        setModels(available);
        // Only the user's own choice: nothing is picked for them.
        setChoice(selected);
      })
      .catch((failure) => {
        if (!cancelled && epoch.current === current) setError(String(failure));
      });
    return () => {
      cancelled = true;
    };
  }, [
    status?.phase,
    status?.connectedAccount,
    status?.planUsage,
    status?.needsReauth,
    privacyEpoch,
    latestStatus,
  ]);

  async function act(action: Exclude<Action, "status">) {
    const current = epoch.current;
    ++reads.current;
    setPending(true);
    setError("");
    try {
      // Signing in never chooses a model: the user picks one below.
      const next = await command(
        action,
        action === "select" ? choice : undefined,
      );
      if (action === "select" && next.selected) saveDefault("chatgpt");
      if (epoch.current === current) setStatus(next);
    } catch (failure) {
      if (epoch.current === current) setError(String(failure));
    } finally {
      if (epoch.current === current) setPending(false);
    }
  }

  const signingIn =
    status?.phase === "signing_in" ||
    (pending && status?.phase !== "connected");
  const reauth = needsSignInAgain(status);
  const locked = status?.savedState === "locked";
  const damaged = status?.savedState === "damaged";
  const connected =
    status?.phase === "connected" && status.planUsage && !reauth;
  return (
    <section className="pane" aria-label="ChatGPT connection">
      {showFirstSignInNotice(status, seen) &&
        // A portal: an animated ancestor would otherwise confine "fixed".
        createPortal(
          <div className="plan-notice-scrim">
            <ModalDialog
              className="plan-notice"
              labelledBy="plan-notice-title"
              onEscape={() => {
                markNoticeSeen(store());
                setSeen(true);
              }}
            >
              <h3 id="plan-notice-title">{NOTICE_TITLE}</h3>
              <p>{NOTICE_BODY}</p>
              <button
                className="primary"
                data-autofocus
                onClick={() => {
                  markNoticeSeen(store());
                  setSeen(true);
                }}
              >
                {NOTICE_ACTION}
              </button>
            </ModalDialog>
          </div>,
          document.body,
        )}
      <div className="section">
        {!connected && (
          <div className="group">
            <div className="row">
              <span className="row-label">
                <span>{OFFER_HEADING}</span>
                <small>{OFFER_BODY}</small>
              </span>
            </div>
          </div>
        )}
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>ChatGPT account</span>
              <small role="status">
                {showIndicator(status) ? (
                  <PlanIndicator />
                ) : connected ? (
                  `Signed in${status.connectedAccount ? ` as ${status.connectedAccount}` : ""}`
                ) : signingIn ? (
                  "Waiting for your browser…"
                ) : reauth ? (
                  REAUTH_STATUS
                ) : locked ? (
                  LOCKED_STATUS
                ) : damaged ? (
                  UNREADABLE_STATUS
                ) : (
                  "Not signed in"
                )}
              </small>
            </span>
            <span className="row-control">
              {signingIn && (
                <button onClick={() => void act("cancel")}>Cancel</button>
              )}
              {locked && !signingIn && (
                // The sign-in may be fine: it is read again, never removed.
                <button
                  className="primary"
                  disabled={pending}
                  onClick={() => void act("retry")}
                >
                  {TRY_AGAIN_LABEL}
                </button>
              )}
              {!connected && !signingIn && !locked && (
                <button
                  className="primary"
                  disabled={busy}
                  onClick={() => void act("connect")}
                >
                  {reauth ? REAUTH_LABEL : SIGN_IN_LABEL}
                </button>
              )}
              {damaged && !signingIn && (
                // Not held back by a dictation: removing a sign-in never waits.
                <button
                  className="destructive"
                  disabled={pending}
                  onClick={() => void act("sign_out")}
                >
                  {REMOVE_SIGN_IN_LABEL}
                </button>
              )}
              {connected && !status?.selected && (
                <button
                  className="primary"
                  disabled={busy || pending || !choice}
                  onClick={() => void act("select")}
                >
                  {USE_FOR_MODES}
                </button>
              )}
            </span>
          </div>
        </div>
        {connected && (
          <div className="group">
            <div className="row">
              <label className="row-label" htmlFor="chatgpt-model">
                <span>Model</span>
                {models.length === 0 && !error ? (
                  <small>No models available yet</small>
                ) : (
                  showIndicator(status) && (
                    <small>
                      <PlanIndicator />
                    </small>
                  )
                )}
              </label>
              <select
                id="chatgpt-model"
                value={choice}
                onChange={(event) => setChoice(event.target.value)}
                disabled={pending || busy}
              >
                <option value="">Choose a model</option>
                {models.map((model) => (
                  <option key={model.slug} value={model.slug}>
                    {model.display_name}
                    {model.image_input === true ? " (reads images)" : ""}
                  </option>
                ))}
              </select>
            </div>
            {status.selected && choice && choice !== status.selectedModel && (
              <div className="row">
                <span className="row-label">
                  <small>Switch to the chosen model</small>
                </span>
                <button
                  disabled={busy || pending || !choice}
                  onClick={() => void act("select")}
                >
                  Apply
                </button>
              </div>
            )}
          </div>
        )}
        {connected && (
          <div className="group">
            <TestConnection
              run={testChatgptConnection}
              disabled={busy || pending}
              scope={`chatgpt:${status.selectedModel ?? ""}`}
              hint={TEST_SUPPORT.chatgpt.note}
            />
          </div>
        )}
        <p className="footnote">
          {connected && !status?.selected
            ? "Prompt and Command are not using ChatGPT yet. "
            : ""}
          {connected && !status?.selected && !choice
            ? `${CHOOSE_MODEL_HINT} `
            : ""}
          {connected ? CONNECTED_NOTE : PREVIEW_NOTE}
          {showApprovalNote(status) && ` ${APPROVAL_NOTE}`}
        </p>
        {locked && !signingIn && (
          <p role="alert" className="composition-error">
            {LOCKED_HINT}
          </p>
        )}
        {reauth && !signingIn && (
          <p role="alert" className="composition-error">
            {REAUTH_BODY}
          </p>
        )}
        {(error || status?.error) && (
          <p role="alert" className="composition-error">
            {error || status?.error}
          </p>
        )}
      </div>
      {status?.phase === "connected" && (
        <ProviderDetails>
          <div className="group">
            <div className="row">
              <span className="row-label">
                <span>Sign out</span>
                <small>Ends this session on your Mac</small>
              </span>
              {/* Not held back by a dictation: signing out never waits. */}
              <button
                className="destructive"
                disabled={pending}
                onClick={() => void act("sign_out")}
              >
                Sign out
              </button>
            </div>
          </div>
        </ProviderDetails>
      )}
    </section>
  );
}
