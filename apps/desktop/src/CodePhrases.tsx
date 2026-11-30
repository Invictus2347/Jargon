import type {
  DeleteMapping,
  LibraryState,
  MappingDraft,
  MappingVersion,
  MappingWrite,
  RestoreMapping,
  VersionRef,
} from "./mappingTypes";
import type {
  CodePhrasePreview,
  CodePhrasePreviewRequest,
} from "./codePhraseTypes";
import { CodePhraseReview } from "./CodePhraseReview";
import { useMappingEditor } from "./useMappingEditor";
import "./CodePhrases.css";
interface CodePhrasesProps {
  library: LibraryState | null;
  busy?: boolean;
  error?: string | null;
  onSave: (request: MappingWrite) => Promise<void>;
  onDelete: (request: DeleteMapping) => Promise<void>;
  onRestore: (request: RestoreMapping) => Promise<void>;
  onHistory: (mappingId: string) => Promise<MappingVersion[]>;
  onSample: () => Promise<MappingDraft>;
  onPreviewInstruction: (
    request: CodePhrasePreviewRequest,
  ) => Promise<CodePhrasePreview>;
  onInvoke: (version: VersionRef) => Promise<void>;
}
function PhraseArt() {
  return (
    <svg
      className="code-phrase-art"
      viewBox="0 0 160 96"
      aria-hidden="true"
      fill="none"
    >
      <rect x="84" y="14" width="64" height="68" rx="9" className="art-card" />
      <path d="M96 32h40M96 44h40M96 56h28" className="art-line" />
      <path
        d="M14 28a10 10 0 0 1 10-10h42a10 10 0 0 1 10 10v20a10 10 0 0 1-10 10H42L28 70V58h-4A10 10 0 0 1 14 48z"
        className="art-bubble"
      />
      <path d="M26 38h34" className="art-line strong" />
      <path d="M62 78c8 0 12 4 20 4" className="art-link" />
      <circle cx="82" cy="82" r="3" className="art-dot" />
    </svg>
  );
}
function messageFor(error: unknown): string {
  return error instanceof Error
    ? error.message
    : typeof error === "string"
      ? error
      : "That didn’t work. Refresh and try again.";
}
export function CodePhrases(props: CodePhrasesProps) {
  const {
    selected,
    setSelected,
    draft,
    setDraft,
    epoch,
    setEpoch,
    error,
    status,
    setStatus,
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
    exampleResults: examples,
    setExampleResults: setExamples,
    editing,
    setEditing,
    disabled,
    stale,
    choose: open,
    close,
    change,
    perform,
    previewRequest: request,
    blank,
  } = useMappingEditor<CodePhrasePreview>({
    library: props.library,
    busy: props.busy,
    kind: "instruction",
    errorText: messageFor,
  });
  const entries =
    props.library?.entries.filter((v) => v.draft.kind === "instruction") ?? [];
  // Opening a phrase also puts its first trigger in "Try a phrase".
  function choose(version: MappingVersion | null) {
    open(version);
    setInput(version?.draft.aliases[0]?.text ?? "");
  }
  return (
    <section
      className="code-phrases section"
      aria-labelledby="code-phrases-heading"
    >
      <div className="section-label">
        <h2 id="code-phrases-heading">Your code phrases</h2>
        {entries.length > 0 && (
          <button
            type="button"
            className="link"
            disabled={disabled}
            onClick={() => choose(null)}
          >
            New code phrase
          </button>
        )}
      </div>
      <ul className="group" role="list" aria-label="Saved code phrases">
        {entries.map((entry) => (
          <li key={entry.mappingId}>
            <button
              type="button"
              className="row row-button"
              disabled={disabled}
              aria-pressed={selected?.mappingId === entry.mappingId}
              onClick={() =>
                selected?.mappingId === entry.mappingId && editing
                  ? close()
                  : choose(entry)
              }
            >
              <span className="row-label">
                <span>{entry.draft.label}</span>
                <small>
                  {entry.draft.aliases.map((a) => `“${a.text}”`).join(", ")}
                </small>
              </span>
              <span className="row-control">
                {!entry.draft.enabled && (
                  <span className="badge quiet">Off</span>
                )}
                {entry.draft.domain && (
                  <span className="badge quiet">{entry.draft.domain}</span>
                )}
              </span>
            </button>
          </li>
        ))}
        {props.library && entries.length === 0 && (
          <li className="empty-state code-phrase-empty">
            <PhraseArt />
            <h3>Say a few words. Get the whole prompt.</h3>
            <p>
              Save a short phrase like “Thank God it’s Friday” and Jargon types
              your full request for you.
            </p>
            <span className="actions">
              <button
                type="button"
                className="primary"
                disabled={disabled}
                onClick={() => choose(null)}
              >
                Create a code phrase
              </button>
              <button
                type="button"
                className="link"
                disabled={disabled}
                onClick={() =>
                  void perform(async (current) => {
                    const sample = await props.onSample();
                    if (!current()) return;
                    setSelected(null);
                    setDraft(sample);
                    setEpoch(props.library?.epoch ?? 0);
                    setInput(sample.aliases[0]?.text ?? "");
                    setHistory(null);
                    setPreview(null);
                    setExamples([]);
                    setEditing(true);
                    setStatus(
                      "Example loaded. It stays off until you save it.",
                    );
                  })
                }
              >
                Try an example
              </button>
            </span>
          </li>
        )}
        {!props.library && !props.error && (
          <li className="row empty-row" role="status">
            <span className="row-label">
              <small>Unlock your vault to see your code phrases.</small>
            </span>
          </li>
        )}
      </ul>
      {(error || props.error) && (
        <p className="footnote code-phrase-error" role="alert">
          {error || props.error}
        </p>
      )}
      {status && (
        <p className="footnote" role="status">
          {status}
        </p>
      )}
      {editing && (
        <form
          className="group inline-editor code-phrase-editor"
          onSubmit={(event) => {
            event.preventDefault();
            void perform(async (current) => {
              await props.onSave({
                expectedEpoch: selected ? epoch : (props.library?.epoch ?? 0),
                mappingId: selected?.mappingId ?? null,
                expectedRevision: selected?.revision ?? null,
                draft,
              });
              if (!current()) return;
              setSelected(null);
              setDraft(blank());
              setPreview(null);
              setHistory(null);
              setExamples([]);
              setEditing(false);
              setStatus("Saved.");
            });
          }}
        >
          <fieldset disabled={disabled}>
            <legend className="editor-title">
              {selected ? selected.draft.label : "New code phrase"}
            </legend>
            {stale && (
              <p role="alert" className="footnote">
                This phrase changed somewhere else. Reopen it before saving.
                Your edits are kept.
              </p>
            )}
            <label>
              Name
              <input
                required
                value={draft.label}
                onChange={(e) => change({ label: e.target.value })}
              />
            </label>
            <fieldset>
              <legend title="You must say exactly this, and nothing else. Add each spelling as its own phrase.">
                When I say
              </legend>
              {draft.aliases.map((alias, i) => (
                <div className="code-phrase-alias" key={i}>
                  <label>
                    <span className="sr-only">Phrase {i + 1}</span>
                    <input
                      required
                      value={alias.text}
                      onChange={(e) =>
                        change({
                          aliases: draft.aliases.map((a, j) =>
                            i === j ? { ...a, text: e.target.value } : a,
                          ),
                        })
                      }
                    />
                  </label>
                  <label className="code-phrase-check">
                    <input
                      type="checkbox"
                      checked={alias.caseSensitive}
                      onChange={(e) =>
                        change({
                          aliases: draft.aliases.map((a, j) =>
                            i === j
                              ? { ...a, caseSensitive: e.target.checked }
                              : a,
                          ),
                        })
                      }
                    />
                    Case sensitive
                  </label>
                  <button
                    type="button"
                    className="quiet"
                    disabled={draft.aliases.length === 1}
                    aria-label={`Remove phrase ${i + 1}`}
                    onClick={() =>
                      change({
                        aliases: draft.aliases.filter((_, j) => i !== j),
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
                  change({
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
                Add another phrase
              </button>
            </fieldset>
            <label>
              Type out
              <textarea
                required
                className="code-phrase-body-input"
                value={draft.body}
                onChange={(e) => change({ body: e.target.value })}
              />
            </label>
            <p className="footnote">Typed as plain text. Nothing runs.</p>
            <details className="editor-more">
              <summary>Details</summary>
              <div className="code-phrase-pair">
                <label title="Only used when you are working in this area.">
                  Area (optional)
                  <input
                    value={draft.domain ?? ""}
                    onChange={(e) => change({ domain: e.target.value || null })}
                  />
                </label>
                <label>
                  Language
                  <input
                    required
                    value={draft.locale}
                    onChange={(e) => change({ locale: e.target.value })}
                  />
                </label>
              </div>
              <div className="code-phrase-pair">
                <label>
                  Author
                  <input
                    required
                    value={draft.author}
                    onChange={(e) => change({ author: e.target.value })}
                  />
                </label>
                <label>
                  Where it came from
                  <input
                    value={draft.source}
                    onChange={(e) => change({ source: e.target.value })}
                  />
                </label>
              </div>
              <label>
                Notes
                <textarea
                  value={draft.applicability}
                  onChange={(e) => change({ applicability: e.target.value })}
                />
              </label>
              <div className="code-phrase-pair">
                <label>
                  Status
                  <select
                    value={draft.approval}
                    onChange={(e) =>
                      change({
                        approval: e.target.value as MappingDraft["approval"],
                      })
                    }
                  >
                    <option value="local">Ready</option>
                    <option value="draft">Draft</option>
                    <option value="revoked">Revoked</option>
                  </select>
                </label>
                <label className="code-phrase-check">
                  <input
                    type="checkbox"
                    checked={draft.enabled}
                    onChange={(e) => change({ enabled: e.target.checked })}
                  />
                  Turned on
                </label>
              </div>
              {selected && (
                <p className="code-phrase-identity">
                  Edit {selected.revision} · {selected.draft.author}
                </p>
              )}
            </details>
            <div className="code-phrase-actions">
              <button type="submit" className="primary" disabled={stale}>
                Save
              </button>
              <button type="button" onClick={close}>
                Cancel
              </button>
              {selected && (
                <>
                  <button
                    type="button"
                    title="Reviews the saved version, not unsaved edits."
                    disabled={
                      stale ||
                      !selected.draft.enabled ||
                      selected.draft.approval !== "local"
                    }
                    onClick={() =>
                      void perform(async (current) => {
                        await props.onInvoke({
                          mappingId: selected.mappingId,
                          versionId: selected.versionId,
                          revision: selected.revision,
                          digest: selected.digest,
                        });
                        if (current()) setStatus("Sent for review.");
                      })
                    }
                  >
                    Review prompt
                  </button>
                  <span className="toolbar-spacer" />
                  <button
                    type="button"
                    className="quiet destructive"
                    disabled={stale}
                    onClick={() =>
                      void perform(async (current) => {
                        await props.onDelete({
                          expectedEpoch: epoch,
                          mappingId: selected.mappingId,
                          expectedRevision: selected.revision,
                        });
                        if (!current()) return;
                        setSelected(null);
                        setDraft(blank());
                        setHistory(null);
                        setPreview(null);
                        setEditing(false);
                        setStatus("Deleted.");
                      })
                    }
                  >
                    Delete
                  </button>
                  <button
                    type="button"
                    className="quiet"
                    onClick={() =>
                      void perform(async (current) => {
                        const versions = await props.onHistory(
                          selected.mappingId,
                        );
                        if (current()) setHistory(versions);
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
                  <article
                    key={version.versionId}
                    className="code-phrase-candidate"
                  >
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
                        void perform(async (current) => {
                          await props.onRestore({
                            expectedEpoch: epoch,
                            mappingId: selected.mappingId,
                            expectedRevision: selected.revision,
                            versionId: version.versionId,
                          });
                          if (current()) {
                            setHistory(null);
                            setStatus("Restored.");
                          }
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
      <details className="row-disclosure code-phrase-preview">
        <summary id="code-phrase-preview-heading">Try a phrase</summary>
        <fieldset className="disclosure-body" disabled={disabled}>
          <label>
            <span className="sr-only">Phrase to try</span>
            <textarea
              value={input}
              onChange={(e) => {
                setInput(e.target.value);
                setPreview(null);
              }}
            />
          </label>
          <div className="code-phrase-pair">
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
              <label className="code-phrase-check">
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
              <label className="code-phrase-check">
                <input
                  type="checkbox"
                  checked={literal}
                  onChange={(e) => {
                    setLiteral(e.target.checked);
                    setPreview(null);
                  }}
                />
                <span>Keep as said</span>
              </label>
            </div>
          </div>
          <div className="code-phrase-actions">
            <button
              type="button"
              onClick={() =>
                void perform(async (current) => {
                  const result = await props.onPreviewInstruction(
                    request(input),
                  );
                  if (current()) setPreview(result);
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
                void perform(async (current) => {
                  const results: string[] = [];
                  for (const [kind, list] of [
                    ["Should match", draft.positiveExamples],
                    ["Should not match", draft.negativeExamples],
                  ] as const)
                    for (const [i, example] of list.entries()) {
                      if (!current()) return;
                      const result = (
                        await props.onPreviewInstruction(request(example.input))
                      ).result;
                      const expected =
                        example.expectedOutput ??
                        (kind === "Should not match"
                          ? example.input
                          : draft.body);
                      const outcome =
                        kind === "Should not match"
                          ? result.outcome === "unchanged"
                          : result.outcome === "review";
                      results.push(
                        `${kind} ${i + 1}: ${outcome && result.mappedText === expected ? "Pass" : "Fail"} — ${result.mappedText}`,
                      );
                    }
                  if (current()) setExamples(results);
                })
              }
            >
              Check examples
            </button>
          </div>
        </fieldset>
        {preview && (
          <div aria-live="polite">
            <CodePhraseReview result={preview.result} preview />
            {preview.warnings.map((w) => (
              <p key={w.code}>{w.message}</p>
            ))}
          </div>
        )}
        {examples.length > 0 && (
          <ul aria-live="polite">
            {examples.map((result, i) => (
              <li key={i}>{result}</li>
            ))}
          </ul>
        )}
      </details>
    </section>
  );
}
