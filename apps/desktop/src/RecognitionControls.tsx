import { useId, useState } from "react";
import type {
  CleanupPreview,
  DictationKey,
  RecognitionConfig,
  RecognitionReceipt,
  RecognitionSnapshot,
} from "./generated/contracts";
import "./RecognitionControls.css";

interface RecognitionControlsProps {
  viewKey: string;
  snapshot: RecognitionSnapshot;
  selectedModel: { id: string; name: string; supportsHints: boolean } | null;
  sessionReceipt: RecognitionReceipt | null;
  available: boolean;
  busy: boolean;
  captureActive: boolean;
  errorMessage?: string;
  statusMessage?: string;
  onSave: (expectedRevision: number, config: RecognitionConfig) => void;
}
export function RecognitionControls(props: RecognitionControlsProps) {
  return (
    <RecognitionBody
      key={`${props.viewKey}:${props.available}:${props.snapshot.revision}:${props.selectedModel?.id}`}
      {...props}
    />
  );
}
function RecognitionBody(props: RecognitionControlsProps) {
  const [draft, setDraft] = useState<RecognitionConfig>(props.snapshot.config);
  const supported = props.selectedModel?.supportsHints === true;
  const disabled = props.busy || props.captureActive || !props.available;
  const update = (index: number, spelling: string) =>
    setDraft({
      ...draft,
      hints: draft.hints.map((hint, row) =>
        row === index ? { ...hint, spelling } : hint,
      ),
    });
  const receipt = props.available ? props.sessionReceipt : null;
  return (
    <section
      className="recognition-controls"
      aria-label="Custom spellings"
      aria-busy={props.busy}
    >
      <p>
        {props.selectedModel
          ? supported
            ? `${props.selectedModel.name} can learn your spellings. Hints help, but don't guarantee a result.`
            : `${props.selectedModel.name} can't use spelling hints. Switch to a Whisper speech model in Models to use them.`
          : "Choose a speech model to add spellings."}
      </p>
      {!props.available ? (
        <p role="status">Spellings are unavailable right now.</p>
      ) : (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            props.onSave(props.snapshot.revision, draft);
          }}
        >
          <label className="recognition-toggle">
            <input
              type="checkbox"
              checked={draft.enabled}
              disabled={disabled || (!supported && !draft.enabled)}
              onChange={(event) =>
                setDraft({ ...draft, enabled: event.currentTarget.checked })
              }
            />
            Use my spellings
          </label>
          {draft.hints.map((hint, index) => (
            <div className="recognition-row" key={index}>
              <label>
                <span>Spelling {index + 1}</span>
                <input
                  value={hint.spelling}
                  disabled={disabled || !supported}
                  maxLength={64}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => update(index, event.currentTarget.value)}
                />
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={hint.enabled}
                  disabled={disabled || !supported}
                  onChange={(event) =>
                    setDraft({
                      ...draft,
                      hints: draft.hints.map((entry, row) =>
                        row === index
                          ? { ...entry, enabled: event.currentTarget.checked }
                          : entry,
                      ),
                    })
                  }
                />
                Include
              </label>
              <button
                type="button"
                disabled={disabled}
                aria-label={`Remove spelling ${index + 1}`}
                onClick={() =>
                  setDraft({
                    ...draft,
                    hints: draft.hints.filter((_, row) => row !== index),
                  })
                }
              >
                Remove
              </button>
            </div>
          ))}
          <div className="recognition-actions">
            <button
              type="button"
              disabled={disabled || !supported || draft.hints.length >= 32}
              onClick={() =>
                setDraft({
                  ...draft,
                  hints: [...draft.hints, { spelling: "", enabled: true }],
                })
              }
            >
              Add spelling
            </button>
            <button
              type="submit"
              disabled={
                disabled ||
                !props.selectedModel ||
                (draft.enabled && !supported)
              }
            >
              Save
            </button>
          </div>
          <p>Up to 32 spellings. Changes apply to your next recording.</p>
        </form>
      )}
      {props.captureActive && (
        <p role="status">
          Finish or cancel the recording before changing spellings.
        </p>
      )}
      {receipt && (
        <p className="recognition-receipt">
          This recording used{" "}
          {receipt.active_hint_count > 0
            ? `${receipt.active_hint_count} spellings`
            : "no spellings"}
          .
        </p>
      )}
      {props.errorMessage && <p role="alert">{props.errorMessage}</p>}
      {props.statusMessage && <p role="status">{props.statusMessage}</p>}
    </section>
  );
}
interface CleanupControlsProps {
  available: boolean;
  busy: boolean;
  literal: boolean;
  eligible: boolean;
  currentSession: DictationKey | null;
  preview: CleanupPreview | null;
  errorMessage?: string;
  onPreview: () => void;
  onApply: () => void;
  onDismiss: () => void;
}
export function CleanupControls(props: CleanupControlsProps) {
  const heading = useId();
  const current = props.currentSession;
  const preview =
    props.available &&
    props.eligible &&
    !props.literal &&
    props.preview &&
    current &&
    props.preview.session.session_id === current.session_id &&
    props.preview.session.generation === current.generation &&
    props.preview.session.revision_id === current.revision_id
      ? props.preview
      : null;
  const disabled =
    props.busy || !props.available || !props.eligible || props.literal;
  return (
    <section
      className="recognition-cleanup"
      aria-labelledby={heading}
      aria-busy={props.busy}
    >
      <h3 id={heading}>Optional spacing cleanup</h3>
      <p>
        Preview repeated spaces before applying a separate Cleaned draft. Every
        word, filler, repetition and punctuation stays intact. Original remains
        available.
      </p>
      {props.literal ? (
        <p>Literal keeps spacing cleanup off.</p>
      ) : (
        !props.eligible && (
          <p>
            Mapped, rewritten and exact code phrase drafts keep their spacing.
            Edit those drafts explicitly instead.
          </p>
        )
      )}
      <button type="button" disabled={disabled} onClick={props.onPreview}>
        Preview spacing cleanup
      </button>
      {preview && (
        <div className="cleanup-comparison">
          <label>
            Current draft
            <textarea readOnly value={preview.before} />
          </label>
          <label>
            Cleaned draft preview
            <textarea readOnly value={preview.after} />
          </label>
          <p role="status">
            {preview.changed
              ? `${preview.removed_spaces} repeated spaces would be removed. No changes have been applied.`
              : "No spacing changes are needed."}
          </p>
          <div className="recognition-actions">
            <button
              type="button"
              disabled={disabled || !preview.changed}
              onClick={props.onApply}
            >
              Apply Cleaned draft
            </button>
            <button type="button" onClick={props.onDismiss}>
              Dismiss cleanup preview
            </button>
          </div>
        </div>
      )}
      {props.errorMessage && <p role="alert">{props.errorMessage}</p>}
    </section>
  );
}
