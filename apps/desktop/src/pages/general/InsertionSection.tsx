import InsertionReceipt from "../../InsertionReceipt";
import { sameOutputSession } from "../../insertion-ipc";
import type { AppState } from "../../useAppState";
export function InsertionSection({ app }: { app: AppState }) {
  const {
    snapshot,
    output,
    busy,
    editing,
    settings,
    outputAction,
    insertDraft,
  } = app;
  if (
    snapshot?.phase !== "ready" ||
    !output ||
    !sameOutputSession(snapshot.session, output.session)
  )
    return null;
  return (
    <>
      {!output.permission_granted && (
        <button
          disabled={busy}
          onClick={() => void outputAction({ kind: "request_permission" })}
        >
          Allow Accessibility for insertion
        </button>
      )}

      {output.destination?.selection_replacement_required &&
        !output.selection_preview && (
          <button
            disabled={busy || editing}
            onClick={() =>
              void outputAction({
                kind: "preview_selection",
                session: output.session,
              })
            }
          >
            Review selected text
          </button>
        )}
      <InsertionReceipt
        approvalKey={`${output.session.session_id}:${output.session.generation}:${output.session.revision_id}:${output.output_revision}:${settings?.revision}`}
        destination={output.destination}
        selectionPreview={output.selection_preview}
        receipt={output.receipt}
        reasonMessage={output.reason_message}
        busy={busy || editing}
        canInsert={output.can_insert && !editing}
        onInsert={() => void insertDraft(false)}
        onReplaceSelection={() => void insertDraft(true)}
        onChooseDestination={() =>
          void outputAction({
            kind: "choose_destination",
            session: output.session,
          })
        }
        onRestoreOriginal={() =>
          output.receipt &&
          void outputAction({
            kind: "restore_original",
            session: output.session,
            operation_id: output.receipt.operation_id,
          })
        }
        onConfirmInserted={() =>
          output.receipt &&
          void outputAction({
            kind: "confirm_inserted",
            session: output.session,
            operation_id: output.receipt.operation_id,
          })
        }
        onRestoreClipboard={() =>
          output.receipt &&
          void outputAction({
            kind: "restore_clipboard",
            session: output.session,
            operation_id: output.receipt.operation_id,
            destination_checked: true,
          })
        }
      />
    </>
  );
}
