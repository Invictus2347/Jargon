import type {
  DeleteMapping,
  LibraryState,
  MappingDraft,
  MappingExample,
  MappingPreview,
  MappingPreviewRequest,
  MappingVersion,
  MappingWrite,
  RestoreMapping,
} from "./mappingTypes";
import { activationFor, useMappingEditor } from "./useMappingEditor";
import "./MappingLibrary.css";
interface MappingLibraryProps {
  library: LibraryState | null;
  busy?: boolean;
  error?: string | null;
  onSave: (request: MappingWrite) => Promise<void>;
  onDelete: (request: DeleteMapping) => Promise<void>;
  onRestore: (request: RestoreMapping) => Promise<void>;
  onHistory: (mappingId: string) => Promise<MappingVersion[]>;
  onPreview: (request: MappingPreviewRequest) => Promise<MappingPreview>;
}
function RowText({ draft }: { draft: MappingDraft }) {
  const [first, ...more] = draft.aliases.map((a) => a.text);
  return (
    <span className="mapping-row-text" title={draft.label}>
      <span className="mapping-trigger">
        {first}
        {more.length > 0 && ` +${more.length}`}
      </span>
      <span className="mapping-arrow"> → </span>
      {draft.body.replace(/\s+/g, " ").trim()}
    </span>
  );
}
function errorText(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return "The operation could not be completed. Refresh the library and try again.";
}
export function MappingLibrary(props: MappingLibraryProps) {
  const {
    selected,
    setSelected,
    draft,
    setDraft,
    epoch,
    error: failure,
    status: message,
    setStatus: setMessage,
    history,
    setHistory,
    input,
    setInput,
    domain,
    setDomain,
    useMappings,
    setUseMappings,
    literal,
    setLiteral,
    preview,
    setPreview,
    exampleResults,
    setExampleResults,
    editing,
    setEditing,
    disabled,
    stale,
    choose,
    close,
    change: update,
    perform,
    previewRequest,
    blank,
  } = useMappingEditor<MappingPreview>({
    library: props.library,
    busy: props.busy,
    kind: "phrase",
    errorText,
  });
  function examples(
    field: "positiveExamples" | "negativeExamples",
    title: string,
    addLabel: string,
  ) {
    const list = draft[field];
    const change = (index: number, patch: Partial<MappingExample>) =>
      update({
        [field]: list.map((example, i) =>
          i === index ? { ...example, ...patch } : example,
        ),
      });
    return (
      <fieldset className="mapping-examples">
        <legend>{title}</legend>
        {list.map((example, i) => (
          <div key={i} className="mapping-example-row">
            <label>
              Say {i + 1}
              <textarea
                value={example.input}
                onChange={(e) => change(i, { input: e.target.value })}
              />
            </label>
            <label>
              Result (optional)
              <textarea
                value={example.expectedOutput ?? ""}
                onChange={(e) =>
                  change(i, { expectedOutput: e.target.value || null })
                }
              />
            </label>
            <button
              type="button"
              aria-label={`Remove ${title.toLowerCase()} ${i + 1}`}
              onClick={() =>
                update({ [field]: list.filter((_, j) => j !== i) })
              }
            >
              Remove
            </button>
          </div>
        ))}
        <button
          type="button"
          onClick={() =>
            update({ [field]: [...list, { input: "", expectedOutput: null }] })
          }
        >
          {addLabel}
        </button>
      </fieldset>
    );
  }
  return (
    <section
      className="mapping-library section"
      aria-labelledby="mapping-library-heading"
    >
      <div className="section-label">
        <h2 id="mapping-library-heading">Your library</h2>
        <button
          type="button"
          className="link"
          disabled={disabled}
          onClick={() => choose(null)}
        >
          Add
        </button>
      </div>
      <ul className="group" role="list" aria-label="Saved phrases">
        {props.library?.entries.map((entry) => (
          <li key={entry.mappingId}>
            <button
              type="button"
              className="row row-button"
              aria-pressed={selected?.mappingId === entry.mappingId}
              disabled={disabled}
              onClick={() =>
                selected?.mappingId === entry.mappingId && editing
                  ? close()
                  : choose(entry)
              }
            >
              <span className="row-label">
                <RowText draft={entry.draft} />
              </span>
              <span className="row-control">
                {!entry.draft.enabled && (
                  <span className="badge quiet">Off</span>
                )}
                {entry.draft.domain && (
                  <span className="badge quiet">{entry.draft.domain}</span>
                )}
                {entry.draft.kind === "meaning" && (
                  <span className="badge">Definition</span>
                )}
              </span>
            </button>
          </li>
        ))}
        {props.library && props.library.entries.length === 0 && (
          <li className="row empty-row">
            <span className="row-label">
              <span>Nothing here yet</span>
              <small>Teach Jargon a phrase, name or acronym.</small>
            </span>
            <button type="button" onClick={() => choose(null)}>
              Add
            </button>
          </li>
        )}
        {!props.library && !props.error && (
          <li className="row empty-row" role="status">
            <span className="row-label">
              <small>Unlock your vault to see your library.</small>
            </span>
          </li>
        )}
      </ul>
      {(props.error || failure) && (
        <p role="alert" className="footnote mapping-error">
          {failure || props.error}
        </p>
      )}
      {message && (
        <p role="status" className="footnote">
          {message}
        </p>
      )}
      {editing && (
        <form
          className="group mapping-editor"
          onSubmit={(event) => {
            event.preventDefault();
            void perform(async () => {
              await props.onSave({
                expectedEpoch: selected ? epoch : (props.library?.epoch ?? 0),
                mappingId: selected?.mappingId ?? null,
                expectedRevision: selected?.revision ?? null,
                draft,
              });
              setMessage("Saved.");
              setSelected(null);
              setDraft(blank());
              setPreview(null);
              setHistory(null);
              setEditing(false);
            });
          }}
        >
          <fieldset disabled={disabled}>
            <legend className="editor-title">
              {selected ? selected.draft.label : "New entry"}
            </legend>
            {stale && (
              <p role="alert" className="footnote">
                This entry changed somewhere else. Reopen it before saving. Your
                edits are kept.
              </p>
            )}
            <div className="mapping-pair">
              <label>
                Name
                <input
                  required
                  maxLength={512}
                  value={draft.label}
                  onChange={(e) => update({ label: e.target.value })}
                />
              </label>
              <label>
                Type
                <select
                  value={draft.kind}
                  onChange={(e) => {
                    const kind = e.target.value as MappingDraft["kind"];
                    update({ kind, activation: activationFor(kind) });
                  }}
                >
                  <option value="phrase">Replaced with text</option>
                  <option value="meaning">Just a definition</option>
                  {draft.kind === "instruction" && (
                    <option value="instruction">Code phrase</option>
                  )}
                </select>
              </label>
            </div>
            <fieldset>
              <legend>When I say</legend>
              {draft.aliases.map((alias, i) => (
                <div className="mapping-alias" key={i}>
                  <label>
                    <span className="sr-only">Trigger {i + 1}</span>
                    <input
                      required
                      value={alias.text}
                      onChange={(e) =>
                        update({
                          aliases: draft.aliases.map((a, j) =>
                            j === i ? { ...a, text: e.target.value } : a,
                          ),
                        })
                      }
                    />
                  </label>
                  <label className="mapping-check">
                    <input
                      type="checkbox"
                      checked={alias.caseSensitive}
                      onChange={(e) =>
                        update({
                          aliases: draft.aliases.map((a, j) =>
                            j === i
                              ? { ...a, caseSensitive: e.target.checked }
                              : a,
                          ),
                        })
                      }
                    />
                    Case sensitive
                  </label>
                  <label className="mapping-check">
                    <input
                      type="checkbox"
                      checked={alias.allowProtectedWholeSpan}
                      onChange={(e) =>
                        update({
                          aliases: draft.aliases.map((a, j) =>
                            j === i
                              ? {
                                  ...a,
                                  allowProtectedWholeSpan: e.target.checked,
                                }
                              : a,
                          ),
                        })
                      }
                    />
                    <span title="Also match a whole web address or email">
                      Links and emails
                    </span>
                  </label>
                  <button
                    type="button"
                    className="quiet"
                    disabled={draft.aliases.length === 1}
                    aria-label={`Remove trigger ${i + 1}`}
                    onClick={() =>
                      update({
                        aliases: draft.aliases.filter((_, j) => j !== i),
                      })
                    }
                  >
                    Remove
                  </button>
                </div>
              ))}
              <button
                type="button"
                className="link"
                disabled={draft.aliases.length >= 20}
                onClick={() =>
                  update({
                    aliases: [
                      ...draft.aliases,
                      {
                        text: "",
                        caseSensitive: false,
                        allowProtectedWholeSpan: false,
                      },
                    ],
                  })
                }
              >
                Add another
              </button>
            </fieldset>
            <label>
              {draft.kind === "meaning" ? "It means" : "Insert"}
              <textarea
                required
                className="mapping-body"
                value={draft.body}
                onChange={(e) => update({ body: e.target.value })}
              />
            </label>
            <p className="footnote">
              {draft.kind === "meaning"
                ? "Background for rewriting. Never typed out."
                : "Typed exactly as written."}
            </p>
            <details className="editor-more">
              <summary>Details</summary>
              <div className="mapping-pair">
                <label>
                  Area (optional)
                  <input
                    value={draft.domain ?? ""}
                    onChange={(e) => update({ domain: e.target.value || null })}
                  />
                </label>
                <label>
                  Language
                  <input
                    required
                    value={draft.locale}
                    onChange={(e) => update({ locale: e.target.value })}
                  />
                </label>
              </div>

              <label>
                Notes
                <textarea
                  value={draft.applicability}
                  onChange={(e) => update({ applicability: e.target.value })}
                />
              </label>
              <div className="mapping-pair">
                <label>
                  Author
                  <input
                    required
                    value={draft.author}
                    onChange={(e) => update({ author: e.target.value })}
                  />
                </label>
                <label>
                  Where it came from
                  <input
                    value={draft.source}
                    onChange={(e) => update({ source: e.target.value })}
                  />
                </label>
              </div>
              <div className="mapping-pair">
                <label>
                  Status
                  <select
                    value={draft.approval}
                    onChange={(e) =>
                      update({
                        approval: e.target.value as MappingDraft["approval"],
                      })
                    }
                  >
                    <option value="local">Ready</option>
                    <option value="draft">Draft</option>
                    <option value="revoked">Revoked</option>
                  </select>
                </label>
                <label className="mapping-check">
                  <input
                    type="checkbox"
                    checked={draft.enabled}
                    onChange={(e) => update({ enabled: e.target.checked })}
                  />
                  Turned on
                </label>
              </div>
              {examples("positiveExamples", "Should match", "Add an example")}
              {examples(
                "negativeExamples",
                "Should not match",
                "Add one that shouldn’t",
              )}
              {selected && (
                <p className="mapping-provenance">
                  Edit {selected.revision} · {selected.draft.author}
                </p>
              )}
            </details>
            <div className="mapping-actions">
              <button type="submit" className="primary" disabled={stale}>
                Save
              </button>
              <button type="button" onClick={close}>
                Cancel
              </button>
              {selected && (
                <>
                  <span className="toolbar-spacer" />
                  <button
                    type="button"
                    className="quiet destructive"
                    disabled={stale}
                    onClick={() =>
                      void perform(async () => {
                        await props.onDelete({
                          expectedEpoch: epoch,
                          mappingId: selected.mappingId,
                          expectedRevision: selected.revision,
                        });
                        setSelected(null);
                        setDraft(blank());
                        setHistory(null);
                        setPreview(null);
                        setEditing(false);
                        setMessage("Deleted.");
                      })
                    }
                  >
                    Delete
                  </button>
                  <button
                    type="button"
                    className="quiet"
                    onClick={() =>
                      void perform(async () => {
                        setHistory(await props.onHistory(selected.mappingId));
                      })
                    }
                  >
                    History
                  </button>
                </>
              )}
            </div>
            {history && selected && (
              <section aria-label="Earlier versions">
                {history.map((version) => (
                  <article className="mapping-history" key={version.versionId}>
                    <strong>
                      Edit {version.revision} · {version.draft.label}
                    </strong>
                    <pre>{version.draft.body}</pre>
                    <button
                      type="button"
                      disabled={
                        stale || version.versionId === selected.versionId
                      }
                      onClick={() =>
                        void perform(async () => {
                          await props.onRestore({
                            expectedEpoch: epoch,
                            mappingId: selected.mappingId,
                            expectedRevision: selected.revision,
                            versionId: version.versionId,
                          });
                          setHistory(null);
                          setMessage(
                            "Restored. Open it again to keep editing.",
                          );
                        })
                      }
                    >
                      Restore this one
                    </button>
                  </article>
                ))}
              </section>
            )}
          </fieldset>
        </form>
      )}
      <details className="row-disclosure mapping-preview">
        <summary id="mapping-preview-heading">Try a sentence</summary>
        <fieldset className="disclosure-body" disabled={disabled}>
          <label>
            <span className="sr-only">Sentence to try</span>
            <textarea
              value={input}
              onChange={(e) => {
                setInput(e.target.value);
                setPreview(null);
              }}
            />
          </label>
          <div className="mapping-pair">
            <label>
              Area
              <input
                value={domain}
                onChange={(e) => {
                  setDomain(e.target.value);
                  setPreview(null);
                }}
              />
            </label>
            <div>
              <label className="mapping-check">
                <input
                  type="checkbox"
                  checked={useMappings}
                  onChange={(e) => {
                    setUseMappings(e.target.checked);
                    setPreview(null);
                  }}
                />
                Use my library
              </label>
              <label className="mapping-check">
                <input
                  type="checkbox"
                  checked={literal}
                  onChange={(e) => {
                    setLiteral(e.target.checked);
                    setPreview(null);
                  }}
                />
                Keep as said
              </label>
            </div>
          </div>
          <div className="mapping-actions">
            <button
              type="button"
              disabled={!draft.label.trim() || !input.trim()}
              onClick={() =>
                void perform(async () => {
                  setPreview(await props.onPreview(previewRequest(input)));
                })
              }
            >
              Try it
            </button>
            <button
              type="button"
              disabled={
                !draft.positiveExamples.length && !draft.negativeExamples.length
              }
              onClick={() =>
                void perform(async () => {
                  const results: string[] = [];
                  for (const [kind, list] of [
                    ["Should match", draft.positiveExamples],
                    ["Should not match", draft.negativeExamples],
                  ] as const) {
                    for (const [i, example] of list.entries()) {
                      const response = await props.onPreview(
                        previewRequest(example.input),
                      );
                      const result = response.result;
                      const expected =
                        example.expectedOutput ??
                        (kind === "Should not match" ? example.input : null);
                      const status =
                        draft.kind === "meaning"
                          ? "Background only"
                          : expected === null
                            ? "No result set"
                            : result.mappedText === expected &&
                                !result.conflicts.length
                              ? "Pass"
                              : "Fail";
                      results.push(
                        `${kind} ${i + 1}: ${status} — ${result.mappedText}`,
                      );
                    }
                  }
                  setExampleResults(results);
                })
              }
            >
              Check examples
            </button>
          </div>
          {!draft.label.trim() && (
            <p className="footnote">
              This tests a library phrase on a sentence. Add or open a phrase
              above first. To try a spoken rewrite, hold the Prompt key instead.
            </p>
          )}
        </fieldset>
        {preview && (
          <div aria-live="polite">
            <h4>Result</h4>
            <pre>{preview.result.mappedText}</pre>
            {preview.result.conflicts.length > 0 && (
              <p role="alert">
                {preview.result.conflicts.length === 1
                  ? "Two entries clash here."
                  : `${preview.result.conflicts.length} clashes here.`}{" "}
                Those words stay as said and nothing is typed automatically.
              </p>
            )}
            <p>
              {preview.result.applied.length} replaced ·{" "}
              {preview.result.meaningEvidence.length} definitions used
            </p>
            {preview.result.meaningEvidence.map((e, i) => (
              <p key={i}>
                <strong>{e.label}:</strong> {e.definition}{" "}
                <em>(background only)</em>
              </p>
            ))}
            {preview.warnings.map((warning) => (
              <p key={warning.code}>{warning.message}</p>
            ))}
          </div>
        )}
        {exampleResults.length > 0 && (
          <ul aria-live="polite">
            {exampleResults.map((result, i) => (
              <li key={i}>{result}</li>
            ))}
          </ul>
        )}
      </details>
    </section>
  );
}
