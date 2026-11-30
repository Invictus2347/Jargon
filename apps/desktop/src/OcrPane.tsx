import { useEffect, useRef, useState } from "react";
import { useSessionKey } from "./useSessionKey";
import { supersede } from "./supersede";
import { listen } from "@tauri-apps/api/event";
import type {
  CompositionView,
  DictationSnapshot,
  OcrCommand,
  OcrHostView,
} from "./generated/contracts";
import { ocrCommand } from "./ipc";
import { OcrContextPane } from "./OcrContextPane";
export function OcrPane({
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
  const [host, setHost] = useState<OcrHostView | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const epoch = useRef(0);
  const blockedKey = useRef<string | null>(null);
  const keyOf = (key: DictationSnapshot["session"]) =>
    key ? `${key.session_id}:${key.generation}:${key.revision_id}` : null;
  const current = useRef(snapshot);
  current.current = snapshot;
  const key = useSessionKey(snapshot.session);
  useEffect(() => {
    const token = ++epoch.current;
    setHost(null);
    setPending(false);
    setError("");
    if (visible && key)
      void ocrCommand({ kind: "get", session: key })
        .then((v) => {
          if (
            token === epoch.current &&
            keyOf(v.snapshot.session) !== blockedKey.current
          )
            setHost(v);
        })
        .catch((e) => {
          if (token === epoch.current) setError(String(e));
        });
    return () => {
      supersede(epoch);
    };
  }, [visible, privacyEpoch, key]);
  useEffect(() => {
    let disposed = false;
    const stops: (() => void)[] = [];
    const matches = (session: CompositionView["session"]) => {
      const key = current.current.session;
      return (
        key &&
        key.session_id === session.session_id &&
        key.generation === session.generation &&
        key.revision_id === session.revision_id
      );
    };
    void listen<OcrHostView>("ocr-status-v1", ({ payload }) => {
      if (
        payload.snapshot.session &&
        matches(payload.snapshot.session) &&
        keyOf(payload.snapshot.session) !== blockedKey.current
      ) {
        ++epoch.current;
        setHost(payload);
        setPending(false);
      }
    })
      .then((stop) => (disposed ? stop() : stops.push(stop)))
      .catch(() => {});
    void listen<CompositionView>("composition-status-v1", ({ payload }) => {
      if (
        matches(payload.session) &&
        ["review", "failed", "cancelled"].includes(payload.phase)
      ) {
        blockedKey.current = keyOf(payload.session);
        ++epoch.current;
        setPending(false);
        setHost((old) =>
          old
            ? {
                ...old,
                armed: false,
                view: { phase: "off", preview: null, error: null },
              }
            : null,
        );
      }
    })
      .then((stop) => (disposed ? stop() : stops.push(stop)))
      .catch(() => {});
    return () => {
      disposed = true;
      stops.forEach((stop) => stop());
    };
  }, []);
  async function act(command: OcrCommand) {
    const token = ++epoch.current;
    if (command.kind === "omit" || command.kind === "cancel") {
      blockedKey.current = keyOf(current.current.session);
      setHost((old) =>
        old
          ? { ...old, view: { phase: "off", preview: null, error: null } }
          : null,
      );
    }
    setPending(true);
    setError("");
    try {
      const next = await ocrCommand(command);
      if (token === epoch.current) {
        if (keyOf(next.snapshot.session) !== blockedKey.current) setHost(next);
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
  return (
    <div className="ctx-pane">
      <OcrContextPane
        view={host?.view ?? { phase: "off", preview: null, error: null }}
        sourceQualified={host?.source_qualified ?? false}
        privacyEpoch={privacyEpoch}
        busy={busy || pending || host?.view.phase === "capturing"}
        onCapture={() =>
          act({ kind: "capture", session, allow_local_ocr: true })
        }
        onSelect={(preview_id, region_ids) =>
          act({ kind: "select_regions", session, preview_id, region_ids })
        }
        onConfirm={(preview_id) =>
          act({ kind: "confirm", session, preview_id })
        }
        onCancel={() => void act({ kind: "cancel", session })}
        onOmit={() => void act({ kind: "omit", session })}
      />
      {(error || host?.notice) && (
        <div className="ctx-detail">
          {error && <p role="alert">{error}</p>}
          {host?.notice && <p role="status">{host.notice}</p>}
        </div>
      )}
    </div>
  );
}
