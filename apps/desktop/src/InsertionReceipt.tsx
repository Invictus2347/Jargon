import { useId, useState } from "react";
import { Icon } from "./Icons";
import "./InsertionReceipt.css";

/** Presentation-only shape. Root supplies actual native snapshots and owns IPC. */
interface InsertionReceiptView {
  operation_id: string;
  outcome: "verified_inserted" | "attempted_unverified" | "not_inserted";
  verification: "readback" | "user_confirmation" | "none";
  clipboard_restored: boolean | null;
  clipboard_recovery_available: boolean;
  original_recovery_available: boolean;
}
interface InsertionReceiptProps {
  /** Change for every session, generation, revision, target or policy change. */
  approvalKey: string;
  destination: {
    display_name: string;
    qualified: boolean;
    selection_replacement_required: boolean;
  } | null;
  selectionPreview: {
    text: string;
    truncated: boolean;
    selected_utf16_length: number;
  } | null;
  receipt: InsertionReceiptView | null;
  /** Root supplies the coarse native reason message, never a target identifier. */
  reasonMessage: string;
  errorMessage?: string;
  busy: boolean;
  canInsert: boolean;
  onInsert: () => void;
  onReplaceSelection: () => void;
  onChooseDestination: () => void;
  onRestoreOriginal: () => void;
  onConfirmInserted: () => void;
  onRestoreClipboard: () => void;
}

export default function InsertionReceipt(props: InsertionReceiptProps) {
  // Remount consent when native authority changes. No local state creates authority.
  return <ReceiptBody key={props.approvalKey} {...props} />;
}
function ReceiptBody(props: InsertionReceiptProps) {
  const headingId = useId();
  const previewId = useId();
  const [replaceApproved, setReplaceApproved] = useState(false);
  const [clipboardChecked, setClipboardChecked] = useState(false);
  const { receipt, destination, selectionPreview, busy } = props;
  const unknown = receipt?.outcome === "attempted_unverified";
  const inserted = receipt?.outcome === "verified_inserted";
  const replace = destination?.selection_replacement_required === true;
  const copyOnly = !receipt && destination?.qualified !== true;
  const previewAvailable =
    selectionPreview !== null && selectionPreview.selected_utf16_length > 0;
  const insertEnabled =
    !busy &&
    !unknown &&
    !inserted &&
    props.canInsert &&
    destination?.qualified === true &&
    (!replace || (previewAvailable && replaceApproved));
  const title = unknown
    ? "Insertion unconfirmed"
    : inserted
      ? receipt.verification === "readback"
        ? "Inserted and verified"
        : "You confirmed insertion"
      : receipt
        ? "Text was not inserted"
        : copyOnly
          ? "Copy-only for now"
          : "Ready to paste";

  const initial = destination?.display_name.trim().charAt(0).toUpperCase();
  const showInsert = !inserted && !unknown && destination?.qualified === true;
  const showChoose = !inserted && !unknown;
  const hasDetail =
    unknown ||
    (inserted && receipt.verification === "user_confirmation") ||
    (!inserted && !unknown && replace) ||
    !!receipt?.clipboard_recovery_available ||
    receipt?.clipboard_restored === false ||
    !!props.errorMessage ||
    !!receipt?.original_recovery_available;

  return (
    <section
      className="insertion-receipt group"
      aria-labelledby={headingId}
      aria-busy={busy}
    >
      <div className="row with-icon insertion-destination-row">
        <span className="row-icon insertion-app-tile" aria-hidden="true">
          {initial ?? <Icon name="laptop" />}
        </span>
        <div
          className="row-label"
          role="status"
          aria-live="polite"
          aria-atomic="true"
          title={props.reasonMessage || undefined}
        >
          <span>
            {destination ? destination.display_name : "No destination"}
          </span>
          <small>
            <span id={headingId}>{title}</span>
            {props.reasonMessage ? ` · ${props.reasonMessage}` : ""}
          </small>
        </div>
        <span className="row-control">
          {showInsert && (
            <button
              type="button"
              className="primary"
              disabled={!insertEnabled}
              onClick={replace ? props.onReplaceSelection : props.onInsert}
            >
              {replace
                ? "Replace selected text"
                : `Paste into ${destination?.display_name ?? "app"}`}
            </button>
          )}
        </span>
      </div>
      {hasDetail && (
        <div className="row-detail insertion-detail">
          {unknown && (
            <p>
              Check the destination before copying or inserting again. Jargon
              will not retry this attempt automatically.
            </p>
          )}
          {inserted && receipt.verification === "user_confirmation" && (
            <p>
              This is your confirmation; Jargon did not verify the field by
              reading it back.
            </p>
          )}
          {!inserted && !unknown && replace && (
            <div className="insertion-selection">
              <p id={previewId}>
                Selected text that would be replaced
                {selectionPreview?.truncated ? " (preview shortened)" : ""}
              </p>
              {previewAvailable ? (
                <>
                  <pre aria-labelledby={previewId}>{selectionPreview.text}</pre>
                  <label>
                    <input
                      type="checkbox"
                      className="check"
                      checked={replaceApproved}
                      disabled={busy}
                      onChange={(event) =>
                        setReplaceApproved(event.target.checked)
                      }
                    />
                    Replace this selection with my draft
                  </label>
                </>
              ) : (
                <p>
                  The selection preview is unavailable. Choose the destination
                  again or use Copy.
                </p>
              )}
            </div>
          )}
          {receipt?.clipboard_recovery_available ? (
            <div className="insertion-clipboard">
              <p title="The prior clipboard is held temporarily.">
                Your draft remains on the clipboard because paste completion is
                unconfirmed.
              </p>
              <label>
                <input
                  type="checkbox"
                  className="check"
                  checked={clipboardChecked}
                  disabled={busy}
                  onChange={(event) =>
                    setClipboardChecked(event.target.checked)
                  }
                />
                I checked the destination and it has finished responding
              </label>
              <button
                type="button"
                disabled={busy || !clipboardChecked}
                onClick={props.onRestoreClipboard}
              >
                Restore prior clipboard if still owned
              </button>
            </div>
          ) : receipt?.clipboard_restored === false ? (
            <p>
              The prior clipboard was not restored. Jargon will not retry
              restoration automatically.
            </p>
          ) : null}
          {(unknown || receipt?.original_recovery_available) && (
            <div className="insertion-actions">
              {unknown && (
                <button
                  type="button"
                  disabled={busy}
                  onClick={props.onConfirmInserted}
                >
                  I checked: it was inserted
                </button>
              )}
              {receipt?.original_recovery_available &&
                receipt.verification === "readback" && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={props.onRestoreOriginal}
                  >
                    Replace inserted draft with Original
                  </button>
                )}
            </div>
          )}
          {props.errorMessage && (
            <p className="insertion-error" role="alert">
              {props.errorMessage}
            </p>
          )}
        </div>
      )}
      {showChoose && (
        <details className="insertion-more" open={copyOnly}>
          <summary>Other options</summary>
          <div className="insertion-more-body">
            <p>
              To change where text goes, click into a text field in another app,
              then pick “Use focused field for draft” from the Jargon menu bar
              icon.
            </p>
            <button
              type="button"
              className="quiet"
              disabled={busy}
              onClick={props.onChooseDestination}
            >
              Choose destination
            </button>
          </div>
        </details>
      )}
    </section>
  );
}
