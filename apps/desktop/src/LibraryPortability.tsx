import { useEffect, useRef, useState } from "react";
import type { LibraryState, MappingDraft, VersionRef } from "./mappingTypes";
import { resolveExportSelection } from "./exportSelection";
import "./JargonPanes.css";
export type PortableFormat = "json" | "csv";
interface ImportRow {
  row: number;
  draft: MappingDraft | null;
  originVersions: VersionRef[];
  errors: string[];
  conflicts: string[];
}
interface ImportPreview {
  baseEpoch: number;
  rows: ImportRow[];
  warnings: string[];
}
export interface ImportSession {
  token: string;
  preview: ImportPreview;
  expiresInSeconds: number;
}
export interface ImportChoice {
  row: number;
  action: "add" | "disabled";
}
interface Props {
  library: LibraryState | null;
  busy?: boolean;
  onPick: (format: PortableFormat) => Promise<ImportSession | null>;
  onApply: (token: string, choices: ImportChoice[]) => Promise<void>;
  onDismiss: () => Promise<void>;
  onExport: (
    selected: VersionRef[],
    format: PortableFormat,
  ) => Promise<boolean>;
}
const kindLabel = (kind: MappingDraft["kind"]) =>
  kind === "meaning"
    ? "Definition"
    : kind === "instruction"
      ? "Code phrase"
      : "Phrase";
export function LibraryPortability({
  library,
  busy = false,
  onPick,
  onApply,
  onExport,
  onDismiss,
}: Props) {
  const [format, setFormat] = useState<PortableFormat>("json");
  const [preview, setPreview] = useState<ImportSession | null>(null);
  const [choices, setChoices] = useState<
    Record<number, "skip" | "add" | "disabled">
  >({});
  const [selected, setSelected] = useState<string[]>([]);
  const [pending, setPending] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [page, setPage] = useState(0);
  const epoch = useRef(0);
  const { entries: selectedEntries, valid: selectionValid } =
    resolveExportSelection(library, selected);
  const selectionChanged = !selectionValid;
  useEffect(() => {
    if (!selectionChanged) return;
    setSelected([]);
    setNotice("Your library changed. Pick again.");
  }, [selectionChanged, library]);
  useEffect(
    () => () => {
      epoch.current++;
      void onDismiss().catch(() => {});
    },
    [onDismiss],
  );
  useEffect(() => {
    if (!preview) return;
    const timer = window.setTimeout(() => {
      setPreview(null);
      setChoices({});
      setNotice("That took too long. Choose the file again.");
    }, preview.expiresInSeconds * 1000);
    return () => window.clearTimeout(timer);
  }, [preview]);
  async function run(operation: () => Promise<void>) {
    const generation = epoch.current;
    setPending(true);
    setError("");
    setNotice("");
    try {
      await operation();
    } catch (e) {
      if (epoch.current === generation) setError(String(e));
    } finally {
      if (epoch.current === generation) setPending(false);
    }
  }
  const disabled = busy || pending || !library;
  const stale =
    preview !== null && preview.preview.baseEpoch !== library?.epoch;
  const activeChoices = Object.entries(choices)
    .filter(([, action]) => action !== "skip")
    .map(([row, action]) => ({
      row: Number(row),
      action: action as "add" | "disabled",
    }));
  const rowsTotal = preview?.preview.rows.length ?? 0;
  return (
    <section className="jp-pane" aria-label="Import and export">
      <div className="group">
        <label className="row">
          <span className="row-label">
            <span>File type</span>
            <small>
              {format === "csv"
                ? "Names and text only"
                : "Everything, including examples"}
            </small>
          </span>
          <select
            value={format}
            disabled={disabled}
            aria-label="File type"
            onChange={(e) => setFormat(e.target.value as PortableFormat)}
          >
            <option value="json">Jargon file</option>
            <option value="csv">Spreadsheet</option>
          </select>
        </label>
        <div className="row">
          <span className="row-label">
            <span>Import</span>
            <small>You review it before anything changes</small>
          </span>
          <span className="row-control">
            <button
              disabled={disabled}
              onClick={() =>
                void run(async () => {
                  const generation = epoch.current;
                  const next = await onPick(format);
                  if (epoch.current !== generation) return;
                  setPreview(next);
                  setPage(0);
                  setChoices(
                    Object.fromEntries(
                      next?.preview.rows.map((row) => [row.row, "skip"]) ?? [],
                    ),
                  );
                })
              }
            >
              Import file…
            </button>
          </span>
        </div>
        <details className="row-expander">
          <summary className="row">
            <span className="row-label">
              <span>Export</span>
              <small>
                {selectedEntries.length > 0
                  ? `${selectedEntries.length} selected`
                  : "Pick what to share"}
              </small>
            </span>
            <span className="row-control" />
          </summary>
          <div className="row-more">
            {library?.entries.map((entry) => (
              <label className="row compact pick" key={entry.mappingId}>
                <input
                  type="checkbox"
                  className="check"
                  disabled={disabled}
                  checked={selected.includes(entry.versionId)}
                  onChange={(event) =>
                    setSelected(
                      event.target.checked
                        ? [...selected, entry.versionId]
                        : selected.filter((id) => id !== entry.versionId),
                    )
                  }
                />
                {entry.draft.label}
                <span className="badge quiet">
                  {kindLabel(entry.draft.kind)}
                </span>
              </label>
            ))}
            {selectionChanged && (
              <p role="status" className="status-text caution">
                Your library changed. Pick again.
              </p>
            )}
            <div className="jp-actions">
              <button
                className="primary"
                disabled={
                  disabled || !selectedEntries.length || selectionChanged
                }
                onClick={() =>
                  void run(async () => {
                    const generation = epoch.current;
                    const refs = selectedEntries.map(
                      ({ mappingId, versionId, revision, digest }) => ({
                        mappingId,
                        versionId,
                        revision,
                        digest,
                      }),
                    );
                    const saved = await onExport(refs, format);
                    if (epoch.current === generation)
                      setNotice(saved ? "Exported." : "Export cancelled.");
                  })
                }
              >
                Export selected…
              </button>
            </div>
          </div>
        </details>
      </div>
      {preview && (
        <section aria-label="Import preview" className="jp-pane">
          <h3 className="section-label">
            Review {rowsTotal} {rowsTotal === 1 ? "entry" : "entries"}
            {rowsTotal > 25 && (
              <span>
                Page {page + 1} of {Math.ceil(rowsTotal / 25)}
              </span>
            )}
          </h3>
          {preview.preview.warnings.map((warning) => (
            <p className="footnote" key={warning}>
              {warning}
            </p>
          ))}
          {stale && (
            <p role="alert" className="error">
              Your library changed. Choose the file again.
            </p>
          )}
          <ul className="group">
            {preview.preview.rows
              .slice(page * 25, (page + 1) * 25)
              .map((row) => (
                <li key={row.row}>
                  <div className="row wrap">
                    <span className="row-label">
                      <span>
                        {row.draft?.label || `Row ${row.row} can’t be read`}
                      </span>
                      {row.conflicts.length > 0 && (
                        <small>Already have: {row.conflicts.join("; ")}</small>
                      )}
                    </span>
                    <span className="row-control">
                      <select
                        aria-label={`Row ${row.row} action`}
                        disabled={disabled || stale || row.errors.length > 0}
                        value={choices[row.row] || "skip"}
                        onChange={(e) =>
                          setChoices({
                            ...choices,
                            [row.row]: e.target.value as
                              | "skip"
                              | "add"
                              | "disabled",
                          })
                        }
                      >
                        <option value="skip">Skip</option>
                        <option value="add">Add</option>
                        <option value="disabled">Add, turned off</option>
                      </select>
                    </span>
                  </div>
                  {row.errors.map((message) => (
                    <div className="row-more" key={message}>
                      <p role="alert" className="status-text caution">
                        {message}
                      </p>
                    </div>
                  ))}
                  {row.draft && (
                    <details className="row-more">
                      <summary>
                        {row.draft.aliases.map((a) => a.text).join(", ")}
                      </summary>
                      <pre className="original-text">{row.draft.body}</pre>
                      <dl>
                        <dt>Type</dt>
                        <dd>{kindLabel(row.draft.kind)}</dd>
                        <dt>Area</dt>
                        <dd>{row.draft.domain ?? "Anything"}</dd>
                        <dt>Status</dt>
                        <dd>
                          {row.draft.enabled && row.draft.approval === "local"
                            ? "Ready"
                            : "Off"}
                        </dd>
                        <dt>Language</dt>
                        <dd>{row.draft.locale}</dd>
                        <dt>Author</dt>
                        <dd>{row.draft.author}</dd>
                        {row.draft.source && (
                          <>
                            <dt>Source</dt>
                            <dd>{row.draft.source}</dd>
                          </>
                        )}
                        {row.draft.applicability && (
                          <>
                            <dt>Notes</dt>
                            <dd>{row.draft.applicability}</dd>
                          </>
                        )}
                      </dl>
                      <details>
                        <summary>Triggers ({row.draft.aliases.length})</summary>
                        <ul>
                          {row.draft.aliases.map((alias, index) => (
                            <li key={index}>
                              <code>{alias.text}</code> ·{" "}
                              {alias.caseSensitive
                                ? "Case sensitive"
                                : "Any case"}
                            </li>
                          ))}
                        </ul>
                      </details>
                      {[
                        {
                          label: "Should match",
                          values: row.draft.positiveExamples,
                        },
                        {
                          label: "Should not match",
                          values: row.draft.negativeExamples,
                        },
                      ].map(({ label, values }) => (
                        <details key={label}>
                          <summary>
                            {label} ({values.length})
                          </summary>
                          {values.length === 0 && <p>None.</p>}
                          {values.map((example, index) => (
                            <section
                              key={index}
                              aria-label={`${label} ${index + 1} for row ${row.row}`}
                            >
                              <p>Input</p>
                              <pre className="original-text">
                                {example.input}
                              </pre>
                              <p>Result</p>
                              {example.expectedOutput === null ? (
                                <p>Not set</p>
                              ) : (
                                <pre className="original-text">
                                  {example.expectedOutput}
                                </pre>
                              )}
                            </section>
                          ))}
                        </details>
                      ))}
                    </details>
                  )}
                </li>
              ))}
          </ul>
          <div className="jp-actions">
            {rowsTotal > 25 && (
              <>
                <button
                  className="quiet"
                  disabled={page === 0}
                  onClick={() => setPage(page - 1)}
                >
                  Previous
                </button>
                <button
                  className="quiet"
                  disabled={(page + 1) * 25 >= rowsTotal}
                  onClick={() => setPage(page + 1)}
                >
                  Next
                </button>
              </>
            )}
            <button
              className="quiet"
              disabled={pending}
              onClick={() =>
                void run(async () => {
                  await onDismiss();
                  setPreview(null);
                  setChoices({});
                })
              }
            >
              Cancel
            </button>
            <button
              className="primary"
              disabled={disabled || stale || activeChoices.length === 0}
              onClick={() =>
                void run(async () => {
                  const generation = epoch.current;
                  await onApply(preview.token, activeChoices);
                  if (epoch.current !== generation) return;
                  setPreview(null);
                  setChoices({});
                  setNotice("Imported.");
                })
              }
            >
              Import {activeChoices.length}
            </button>
          </div>
        </section>
      )}
      {notice && (
        <p role="status" className="footnote">
          {notice}
        </p>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </section>
  );
}
