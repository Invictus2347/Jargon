import { listen } from "@tauri-apps/api/event";
import { useSessionKey } from "./useSessionKey";
import { supersede } from "./supersede";
import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "./Icons";
import type {
  DictationSnapshot,
  ScreenshotCommand,
  ScreenshotView,
  ReplyStance,
  CompositionView,
} from "./generated/contracts";
import { ScreenshotPreviewPane } from "./ScreenshotPreviewPane";
import { screenshotCommand } from "./ipc";
export function ScreenshotPane({
  snapshot,
  privacyEpoch,
  visible,
  busy,
  onSnapshot,
}: {
  snapshot: DictationSnapshot;
  privacyEpoch: number;
  visible: boolean;
  busy: boolean;
  onSnapshot: (value: DictationSnapshot) => void;
}) {
  const [view, setView] = useState<ScreenshotView | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const current = useRef({ snapshot, visible });
  current.current = { snapshot, visible };
  const epoch = useRef(0);
  const details = useRef<HTMLDetailsElement>(null);
  const imageId = view?.preview?.image_id;
  useEffect(() => {
    if (imageId !== undefined || error)
      details.current?.setAttribute("open", "");
  }, [imageId, error]);
  const key = useSessionKey(snapshot.session);
  useEffect(() => {
    const token = ++epoch.current;
    setView(null);
    setError("");
    setPending(false);
    if (visible && key)
      void screenshotCommand<ScreenshotView>({
        kind: "get",
        session: key,
      })
        .then((next) => {
          if (token === epoch.current) setView(next);
        })
        .catch((e: unknown) => {
          if (token === epoch.current) setError(String(e));
        });
    return () => {
      supersede(epoch);
    };
  }, [privacyEpoch, visible, key]);
  useEffect(() => {
    let disposed = false;
    let stop: (() => void) | undefined;
    void listen<CompositionView>("composition-status-v1", ({ payload }) => {
      const session = current.current.snapshot.session;
      if (
        !session ||
        payload.session.session_id !== session.session_id ||
        payload.session.generation !== session.generation ||
        payload.session.revision_id !== session.revision_id
      )
        return;
      if (["failed", "cancelled", "review"].includes(payload.phase)) {
        ++epoch.current;
        setPending(false);
        setView((previous) =>
          previous
            ? {
                ...previous,
                preview: null,
                grant_proposal: null,
                consent_granted: false,
              }
            : null,
        );
      }
    })
      .then((unlisten) => {
        if (disposed) unlisten();
        else stop = unlisten;
      })
      .catch(() => {});
    return () => {
      disposed = true;
      stop?.();
    };
  }, []);
  const fetchPreview = useCallback(async (image_id: string) => {
    const session = current.current.snapshot.session;
    if (!session || !current.current.visible)
      throw new Error("Screenshot preview closed.");
    return screenshotCommand<number[]>({
      kind: "preview_bytes",
      session,
      image_id,
    });
  }, []);
  async function act(command: ScreenshotCommand) {
    const token = ++epoch.current;
    if (command.kind === "omit" || command.kind === "revoke")
      setView((previous) =>
        previous
          ? {
              ...previous,
              preview: null,
              grant_proposal: null,
              consent_granted: false,
            }
          : null,
      );
    setPending(true);
    setError("");
    try {
      const next = await screenshotCommand<ScreenshotView>(command);
      if (token === epoch.current) {
        setView(next);
        onSnapshot(next.snapshot);
      }
    } catch (e) {
      if (token === epoch.current) setError(String(e));
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  if (!visible || !snapshot.session) return null;
  const session = snapshot.session;
  const disabled = busy || pending;
  return (
    <div className="ctx-pane" aria-label="Screenshot context" role="group">
      <details className="row-expander" ref={details}>
        <summary
          className="row with-icon"
          title="Click into the window you want, then choose “Use focused window screenshot” from the Jargon menu bar icon. You approve each image before it is sent."
        >
          <span className="row-icon">
            <Icon name="laptop" />
          </span>
          <span className="row-label">
            <span>Screenshot</span>
            <small title={view?.notice}>
              {view
                ? view.notice || "Off"
                : "Reading native screenshot status…"}
            </small>
          </span>
          <span className="row-control" />
        </summary>
        <div className="disclosure-body ctx-detail">
          <p>
            Click into the window you want, then choose “Use focused window
            screenshot” from the Jargon menu bar icon. You approve each image
            before it is sent.
          </p>
          {view?.preview && (
            <>
              <ScreenshotPreviewPane
                preview={view.preview}
                privacyEpoch={privacyEpoch}
                busy={disabled}
                fetchPreview={fetchPreview}
                onCrop={(image_id, crop) =>
                  act({ kind: "crop", session, image_id, crop })
                }
                onConfirm={(image_id) =>
                  act({ kind: "confirm_preview", session, image_id })
                }
                onCancel={() => void act({ kind: "omit", session })}
                onRefresh={() =>
                  setError(
                    "Focus the source window and use the screenshot menu action to capture it again.",
                  )
                }
              />
              {view.grant_proposal && (
                <>
                  <p title="A screenshot may include more private information than readable text. Provider usage and retention apply.">
                    Image processing destination:{" "}
                    {view.grant_proposal.binding.model_id} at{" "}
                    {view.grant_proposal.binding.origin}. A screenshot may
                    include more private information than text.
                  </p>
                  <div className="actions">
                    <button
                      disabled={
                        disabled ||
                        view.consent_granted ||
                        !view.preview.preview_confirmed
                      }
                      onClick={() =>
                        view.grant_proposal &&
                        void act({
                          kind: "grant_image",
                          session,
                          grant: view.grant_proposal,
                        })
                      }
                    >
                      {view.consent_granted
                        ? "This image approved"
                        : "Approve this image for this connection"}
                    </button>
                  </div>
                  <p>
                    Also enable the separate Images data class on this
                    connection. Approval alone never sends.
                  </p>
                </>
              )}
              <label>
                Screenshot task
                <select
                  disabled={disabled}
                  value={view.reply_stance ?? "analyze"}
                  onChange={(event) => {
                    const stance = event.target.value;
                    void act(
                      stance === "analyze"
                        ? { kind: "analyze", session }
                        : {
                            kind: "set_reply_stance",
                            session,
                            stance: stance as ReplyStance,
                            custom: null,
                          },
                    );
                  }}
                >
                  <option value="analyze">
                    Answer or rewrite using the screenshot
                  </option>
                  <option value="accept">Draft a reply: accept</option>
                  <option value="decline">Draft a reply: decline</option>
                  <option value="noncommittal">
                    Draft a reply: noncommittal
                  </option>
                </select>
              </label>
              <p title="A screenshot cannot decide your availability or commitments.">
                Use Compose below for a reviewed proposal.
              </p>
            </>
          )}
          {view?.requested && (
            <div className="actions">
              <button
                className="quiet"
                disabled={disabled}
                onClick={() => void act({ kind: "omit", session })}
              >
                Omit screenshot context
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
