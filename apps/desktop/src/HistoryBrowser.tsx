import { useEffect, useId, useState } from "react";
import type { HistoryPageProps, HistoryRetentionView } from "./historyView";
import "./HistoryBrowser.css";
function when(value: number): string {
  const date = new Date(value);
  return Number.isFinite(date.getTime())
    ? date.toLocaleString()
    : "Time unavailable";
}
/** Compact, Finder-style timestamp: "Today 8:38 PM", "Yesterday …", "Oct 1 …". */
function short(value: number): string {
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return "Time unavailable";
  const time = date.toLocaleTimeString([], {
    hour: "numeric",
    minute: "2-digit",
  });
  const day = new Date(date);
  day.setHours(0, 0, 0, 0);
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const diff = Math.round((today.getTime() - day.getTime()) / 86_400_000);
  if (diff === 0) return `Today ${time}`;
  if (diff === 1) return `Yesterday ${time}`;
  return `${date.toLocaleDateString([], { month: "short", day: "numeric" })} ${time}`;
}
/** Stacked notes with a sparkle: the warm picture for an empty or off history. */
function Notes() {
  return (
    <svg
      className="history-illustration"
      viewBox="0 0 132 96"
      width="132"
      height="96"
      aria-hidden="true"
    >
      <rect
        x="26"
        y="14"
        width="76"
        height="54"
        rx="10"
        className="ill-back"
        transform="rotate(-7 64 41)"
      />
      <rect
        x="26"
        y="14"
        width="76"
        height="54"
        rx="10"
        className="ill-mid"
        transform="rotate(5 64 41)"
      />
      <rect
        x="20"
        y="24"
        width="86"
        height="58"
        rx="11"
        className="ill-front"
      />
      <rect x="33" y="39" width="46" height="6" rx="3" className="ill-ink" />
      <rect x="33" y="52" width="60" height="5" rx="2.5" className="ill-line" />
      <rect x="33" y="63" width="38" height="5" rx="2.5" className="ill-line" />
      <circle cx="104" cy="26" r="12" className="ill-spark" />
      <path
        d="M104 19.5l1.7 4.1 4.1 1.7-4.1 1.7-1.7 4.1-1.7-4.1-4.1-1.7 4.1-1.7z"
        className="ill-spark-star"
      />
    </svg>
  );
}
export default function HistoryBrowser(props: HistoryPageProps) {
  return <HistoryBody key={props.viewKey} {...props} />;
}
function HistoryBody(props: HistoryPageProps) {
  const heading = useId();
  const retentionLabel = useId();
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [deleteAllApproved, setDeleteAllApproved] = useState(false);
  const [disableApproved, setDisableApproved] = useState(false);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  useEffect(() => {
    if (!copiedId) return;
    const timer = window.setTimeout(() => setCopiedId(null), 1600);
    return () => window.clearTimeout(timer);
  }, [copiedId]);
  const disabled = props.busy || !props.available;
  const contentDisabled =
    disabled || props.status.clock_rollback || !props.status.enabled;
  const selected =
    props.available &&
    props.status.enabled &&
    !props.status.clock_rollback &&
    props.entries.some((entry) => entry.id === props.selected?.summary.id)
      ? props.selected
      : null;
  const currentIds = selectedIds.filter((id) =>
    props.entries.some((entry) => entry.id === id),
  );
  return (
    <section
      className="history-page"
      aria-labelledby={heading}
      aria-busy={props.busy}
    >
      <h2 id={heading} className="sr-only">
        Saved history
      </h2>
      {props.policyMessage && (
        <p className="history-notice">{props.policyMessage}</p>
      )}
      {!props.available && (
        <p role="status" className="history-notice">
          History is unavailable right now. Your current draft is unaffected.
        </p>
      )}
      {!props.status.enabled ? (
        <div className="group history-off">
          <Notes />
          <h2>History is off. Yours to turn on.</h2>
          <p>
            Keep the text you choose, encrypted on this Mac, for up to 30 days.
            Never audio.
          </p>
          <button
            type="button"
            className="primary large"
            disabled={disabled || !props.policyAllowsHistory}
            onClick={props.onEnable}
          >
            Turn on history
          </button>
        </div>
      ) : (
        <>
          {props.status.clock_rollback && (
            <p role="alert" className="history-notice">
              The clock moved backward, so saved history was cleared. Saving
              resumes when the clock catches up.
            </p>
          )}
          {props.available && props.entries.length === 0 ? (
            <div className="group history-off history-empty">
              <Notes />
              <h2>Your words will gather here.</h2>
              <p>
                Dictate something, then choose Save to history. It stays on this
                Mac.
              </p>
            </div>
          ) : (
            <section className="section" aria-labelledby={`${heading}-saved`}>
              <div className="section-label">
                <h3 id={`${heading}-saved`}>
                  Saved <span>· {props.status.count}</span>
                </h3>
                <span className="actions">
                  {currentIds.length > 0 && (
                    <button
                      type="button"
                      className="link"
                      title="Exported files are outside Jargon’s retention and deletion"
                      disabled={contentDisabled}
                      onClick={() => props.onExportSelected(currentIds)}
                    >
                      Export {currentIds.length}
                    </button>
                  )}
                  {props.onRefresh && (
                    <button
                      type="button"
                      className="link"
                      disabled={props.busy}
                      onClick={props.onRefresh}
                    >
                      Refresh
                    </button>
                  )}
                </span>
              </div>
              <ul className="group history-list" role="list">
                {props.entries.map((entry) => {
                  const open = selected?.summary.id === entry.id;
                  const title = entry.snippet?.trim() || "Saved text";
                  return (
                    <li key={entry.id} className={open ? "open" : ""}>
                      <div className="row history-entry">
                        <button
                          type="button"
                          className="history-row"
                          disabled={contentDisabled}
                          aria-expanded={open}
                          onClick={() => props.onInspect(entry.id)}
                          title={when(entry.completed_at_ms)}
                        >
                          <span className={open ? "sr-only" : "history-title"}>
                            {title}
                          </span>
                          {entry.screenshot && (
                            <span className="badge quiet">
                              Sent a screenshot
                            </span>
                          )}
                          <span className="history-time">
                            {short(entry.completed_at_ms)}
                          </span>
                        </button>
                        <button
                          type="button"
                          className={`quiet history-copy ${
                            copiedId === entry.id ? "copied" : ""
                          }`}
                          disabled={contentDisabled}
                          onClick={() =>
                            void props.onCopy(entry.id).then((ok) => {
                              if (ok) setCopiedId(entry.id);
                            })
                          }
                        >
                          {copiedId === entry.id ? "Copied" : "Copy"}
                        </button>
                        <input
                          type="checkbox"
                          className="check"
                          disabled={contentDisabled}
                          checked={currentIds.includes(entry.id)}
                          aria-label={`Select “${title}” for export`}
                          onChange={(event) =>
                            setSelectedIds(
                              event.target.checked
                                ? [...currentIds, entry.id]
                                : currentIds.filter((id) => id !== entry.id),
                            )
                          }
                        />
                      </div>
                      {open && selected && (
                        <div className="history-inspection">
                          <pre tabIndex={0} aria-label="Saved text">
                            {selected.text}
                          </pre>
                          <div className="history-actions">
                            <span className="toolbar-spacer" />
                            <button
                              type="button"
                              className={`quiet ${
                                copiedId === entry.id ? "copied" : ""
                              }`}
                              disabled={contentDisabled}
                              onClick={() =>
                                void props.onCopy(entry.id).then((ok) => {
                                  if (ok) setCopiedId(entry.id);
                                })
                              }
                            >
                              {copiedId === entry.id ? "Copied" : "Copy"}
                            </button>
                            <button
                              type="button"
                              className="quiet destructive"
                              disabled={contentDisabled}
                              onClick={() =>
                                selected && props.onDelete(selected.summary.id)
                              }
                            >
                              Delete
                            </button>
                            <button
                              type="button"
                              className="primary"
                              title="Creates a new draft for review. Nothing runs or is inserted."
                              disabled={contentDisabled}
                              onClick={() =>
                                selected &&
                                props.onRestoreToReview(selected.summary.id)
                              }
                            >
                              Open as draft
                            </button>
                          </div>
                        </div>
                      )}
                    </li>
                  );
                })}
                {props.hasMore && (
                  <li className="row">
                    <button
                      type="button"
                      className="quiet"
                      disabled={contentDisabled}
                      onClick={props.onLoadMore}
                    >
                      Load more
                    </button>
                  </li>
                )}
              </ul>
            </section>
          )}
          <section className="section" aria-labelledby={retentionLabel}>
            <h3 className="section-label">Settings</h3>
            <div className="group">
              <div className="row">
                <label
                  className="row-label"
                  id={retentionLabel}
                  htmlFor={`${retentionLabel}-choice`}
                >
                  <span>Keep new text for</span>
                  <small>Shortening also removes older text</small>
                </label>
                <select
                  id={`${retentionLabel}-choice`}
                  value={props.status.retention}
                  disabled={disabled || !props.policyAllowsHistory}
                  onChange={(event) =>
                    props.onRetentionChange(
                      event.target.value as HistoryRetentionView,
                    )
                  }
                >
                  <option value="one_day">1 day</option>
                  <option value="seven_days">7 days</option>
                  <option value="thirty_days">30 days</option>
                </select>
              </div>
              {props.status.count > 0 && (
                <div className="row">
                  <span className="row-label">
                    <span>Delete all saved text</span>
                    <small>Keeps your settings and library</small>
                  </span>
                  <ConfirmButton
                    label="Delete all…"
                    confirm="Delete all"
                    disabled={disabled}
                    approved={deleteAllApproved}
                    onApprove={setDeleteAllApproved}
                    onConfirm={props.onDeleteAll}
                  />
                </div>
              )}
              <div className="row">
                <span className="row-label">
                  <span>Turn off history</span>
                  <small>Also deletes everything saved</small>
                </span>
                <ConfirmButton
                  label="Turn off…"
                  confirm="Turn off and delete"
                  disabled={disabled}
                  approved={disableApproved}
                  onApprove={setDisableApproved}
                  onConfirm={props.onDisableAndDelete}
                />
              </div>
            </div>
          </section>
        </>
      )}
      <p className="footnote">Jargon keeps no backups of saved text.</p>
      {props.statusMessage && (
        <p role="status" aria-live="polite" className="footnote">
          {props.statusMessage}
        </p>
      )}
      {props.errorMessage && (
        <p className="footnote history-error" role="alert">
          {props.errorMessage}
        </p>
      )}
    </section>
  );
}
/** Two-step destructive action: first press arms, second press confirms. */
function ConfirmButton({
  label,
  confirm,
  disabled,
  approved,
  onApprove,
  onConfirm,
}: {
  label: string;
  confirm: string;
  disabled: boolean;
  approved: boolean;
  onApprove: (value: boolean) => void;
  onConfirm: () => void;
}) {
  return approved ? (
    <span className="actions">
      <button type="button" className="quiet" onClick={() => onApprove(false)}>
        Cancel
      </button>
      <button
        type="button"
        className="danger"
        disabled={disabled}
        onClick={onConfirm}
        autoFocus
      >
        {confirm}
      </button>
    </span>
  ) : (
    <button type="button" disabled={disabled} onClick={() => onApprove(true)}>
      {label}
    </button>
  );
}
