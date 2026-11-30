import { useEffect, useRef, useState } from "react";
import { useSessionKey } from "./useSessionKey";
import { supersede } from "./supersede";
import { RecognitionControls, CleanupControls } from "./RecognitionControls";
import { recognitionCommand } from "./ipc";
import { dictate } from "./dictation-ipc";
import type { SpeechState } from "./dictation-ipc";
import type {
  CleanupPreview,
  DictationSnapshot,
  RecognitionCommand,
  RecognitionReply,
} from "./generated/contracts";
import { sameOutputSession } from "./insertion-ipc";
import { Icon } from "./Icons";
type Settings = Extract<RecognitionReply, { kind: "settings" }>;

export function RecognitionPane({
  speech,
  busy,
  active,
  privacyEpoch,
}: {
  speech: SpeechState | null;
  busy: boolean;
  active: boolean;
  privacyEpoch: number;
}) {
  const [value, setValue] = useState<Settings | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const [shown, setShown] = useState(privacyEpoch === 0);
  const epoch = useRef(0);
  useEffect(() => {
    const token = ++epoch.current;
    if (shown)
      void recognitionCommand({ kind: "get" })
        .then((reply) => {
          if (token === epoch.current && reply.kind === "settings")
            setValue(reply);
        })
        .catch((e: unknown) => {
          if (token === epoch.current) setError(String(e));
        });
    return () => {
      supersede(epoch);
    };
  }, [shown, speech?.status.selectedModelId]);
  const model = speech?.catalog.find(
    (entry) => entry.id === speech.status.selectedModelId,
  );
  if (!shown)
    return (
      <section className="card details">
        <button onClick={() => setShown(true)}>
          Show recognition spellings
        </button>
      </section>
    );
  return (
    <RecognitionControls
      viewKey={String(privacyEpoch)}
      snapshot={
        value?.snapshot ?? {
          revision: 0,
          config: { enabled: false, hints: [] },
        }
      }
      selectedModel={
        model
          ? {
              id: model.id,
              name: model.name,
              supportsHints: model.supportsInitialPrompt,
            }
          : null
      }
      sessionReceipt={null}
      available={value !== null}
      busy={busy || pending}
      captureActive={active}
      errorMessage={error}
      onSave={(expected_revision, config) => {
        if (pending) return;
        const token = epoch.current;
        setPending(true);
        setError("");
        void recognitionCommand({ kind: "save", expected_revision, config })
          .then((reply) => {
            if (token === epoch.current && reply.kind === "settings")
              setValue(reply);
          })
          .catch((e: unknown) => {
            if (token === epoch.current) setError(String(e));
          })
          .finally(() => {
            if (token === epoch.current) setPending(false);
          });
      }}
    />
  );
}

export function CleanupPane({
  snapshot,
  busy,
  onSnapshot,
}: {
  snapshot: DictationSnapshot;
  busy: boolean;
  onSnapshot: (value: DictationSnapshot) => void;
}) {
  const [value, setValue] = useState<Settings | null>(null);
  const [preview, setPreview] = useState<CleanupPreview | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const epoch = useRef(0);
  const details = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    if (preview || error) details.current?.setAttribute("open", "");
  }, [preview, error]);
  const key = useSessionKey(snapshot.session);
  useEffect(() => {
    const token = ++epoch.current;
    setValue(null);
    setPreview(null);
    setPending(false);
    setError("");
    void recognitionCommand({ kind: "get" })
      .then((reply) => {
        if (
          token === epoch.current &&
          reply.kind === "settings" &&
          reply.session !== null &&
          key !== null &&
          sameOutputSession(reply.session, key)
        )
          setValue(reply);
      })
      .catch((e: unknown) => {
        if (token === epoch.current) setError(String(e));
      });
    return () => {
      supersede(epoch);
      if (key)
        void recognitionCommand({
          kind: "dismiss_cleanup",
          session: key,
        }).catch(() => {});
    };
  }, [key]);
  const act = async (command: RecognitionCommand) => {
    if (pending) return;
    const token = epoch.current;
    setPending(true);
    setError("");
    try {
      const reply = await recognitionCommand(command);
      if (token !== epoch.current) return;
      if (reply.kind === "preview") setPreview(reply.preview);
      else if (reply.kind === "applied") {
        setPreview(null);
        const current = await dictate({ kind: "snapshot" });
        if (token === epoch.current) onSnapshot(current);
      } else setPreview(null);
    } catch (e) {
      if (token === epoch.current) {
        setPreview(null);
        setError(String(e));
      }
    } finally {
      if (token === epoch.current) setPending(false);
    }
  };
  return (
    <div className="ctx-pane">
      <details className="row-expander" ref={details}>
        <summary
          className="row with-icon"
          title="Preview repeated spaces before applying a separate Cleaned draft. Every word, filler, repetition and punctuation stays intact. Original remains available."
        >
          <span className="row-icon">
            <Icon name="pulse" />
          </span>
          <span className="row-label">
            <span>Spacing cleanup</span>
            <small>
              {value?.draft_kind === "cleaned"
                ? "Cleaned draft in use"
                : value && !value.cleanup_eligible
                  ? "Not available for this draft"
                  : "Preview repeated spaces"}
            </small>
          </span>
          <span className="row-control" />
        </summary>
        <div className="disclosure-body ctx-detail">
          {value?.draft_kind === "cleaned" && (
            <p className="small">
              Cleaned draft · spacing only. Original is unchanged.
            </p>
          )}
          {value?.session_receipt && (
            <p className="small">
              This recording used {value.session_receipt.active_hint_count}{" "}
              native spelling hints
              {value.session_receipt.literal ? " · Literal" : ""}.
            </p>
          )}
          <CleanupControls
            available={value !== null}
            busy={busy || pending}
            eligible={value?.cleanup_eligible ?? false}
            literal={value?.session_receipt?.literal ?? false}
            currentSession={snapshot.session}
            preview={preview}
            errorMessage={error}
            onPreview={() => {
              if (snapshot.session)
                void act({
                  kind: "preview_cleanup",
                  session: snapshot.session,
                });
            }}
            onApply={() => {
              if (snapshot.session)
                void act({ kind: "apply_cleanup", session: snapshot.session });
            }}
            onDismiss={() => {
              if (snapshot.session)
                void act({
                  kind: "dismiss_cleanup",
                  session: snapshot.session,
                });
            }}
          />
        </div>
      </details>
    </div>
  );
}
