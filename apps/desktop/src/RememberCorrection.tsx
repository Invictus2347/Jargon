import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import { Icon } from "./Icons";
import type { LibraryState, MappingDraft, MappingWrite } from "./mappingTypes";

interface Props {
  library: LibraryState | null;
  original: string;
  draft: string;
  busy: boolean;
  onSave: (write: MappingWrite) => Promise<void>;
}
/** No passive learning: the reviewed rule is saved only by this explicit action. */
export function RememberCorrection(props: Props) {
  const lifecycle = useRef(0);
  useEffect(() => {
    ++lifecycle.current;
    return () => {
      supersede(lifecycle);
    };
  }, []);
  const [open, setOpen] = useState(false);
  const [trigger, setTrigger] = useState("");
  const [replacement, setReplacement] = useState("");
  const [kind, setKind] = useState<"phrase" | "meaning">("phrase");
  const [domain, setDomain] = useState("");
  const [example, setExample] = useState(props.original);
  const [expected, setExpected] = useState(props.draft);
  const [review, setReview] = useState<MappingDraft | null>(null);
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState("");
  const disabled = props.busy || pending || !props.library;
  if (!open)
    return (
      <div className="ctx-pane">
        <div className="row with-icon">
          <span className="row-icon">
            <Icon name="book" />
          </span>
          <span className="row-label">
            <span>Corrections</span>
            <small>Save a rule you approve</small>
          </span>
          <span className="row-control">
            <button disabled={disabled} onClick={() => setOpen(true)}>
              Remember a correction
            </button>
          </span>
        </div>
      </div>
    );
  return (
    <div className="ctx-pane">
      <section aria-labelledby="remember-heading">
        <div className="row with-icon">
          <span className="row-icon">
            <Icon name="book" />
          </span>
          <span
            className="row-label"
            title="Save a personal rule for later use. Your full history is never used for learning. Edit, disable or delete this rule in the Jargon library."
          >
            <span id="remember-heading">Remember only what you approve</span>
            <small>Saved to your personal library</small>
          </span>
        </div>
        <div className="ctx-detail">
          {!review ? (
            <form
              onSubmit={(e) => {
                e.preventDefault();
                setMessage("");
                setReview({
                  label: trigger.trim(),
                  aliases: [
                    {
                      text: trigger.trim(),
                      caseSensitive: false,
                      allowProtectedWholeSpan: false,
                    },
                  ],
                  kind,
                  activation: kind === "phrase" ? "inline" : "evidence_only",
                  body: replacement,
                  domain: domain.trim() || null,
                  locale: "en",
                  scope: "personal",
                  source: "Explicitly approved correction",
                  author: "local user",
                  applicability: domain.trim()
                    ? `Only in the selected ${domain.trim()} domain.`
                    : "Personal, any selected domain.",
                  positiveExamples: example.trim()
                    ? [{ input: example, expectedOutput: expected || null }]
                    : [],
                  negativeExamples: [],
                  approval: "local",
                  enabled: true,
                });
              }}
            >
              <label>
                Rule type
                <select
                  value={kind}
                  onChange={(e) => setKind(e.target.value as typeof kind)}
                  disabled={disabled}
                >
                  <option value="phrase">Exact phrase correction</option>
                  <option value="meaning">Meaning for jargonization</option>
                </select>
              </label>
              <label>
                When I say
                <input
                  required
                  maxLength={256}
                  value={trigger}
                  onChange={(e) => setTrigger(e.target.value)}
                  disabled={disabled}
                />
              </label>
              <label>
                {kind === "phrase" ? "Use this exact text" : "This means"}
                <textarea
                  required
                  maxLength={4096}
                  value={replacement}
                  onChange={(e) => setReplacement(e.target.value)}
                  disabled={disabled}
                />
              </label>
              <details className="editor-more">
                <summary>More options</summary>
                <div className="ctx-detail-stack">
                  <label>
                    Domain scope (optional)
                    <input
                      maxLength={128}
                      placeholder="Any domain"
                      title="A domain-scoped rule applies only when you explicitly select that domain. This saves to your personal library."
                      value={domain}
                      onChange={(e) => setDomain(e.target.value)}
                      disabled={disabled}
                    />
                  </label>
                  <label>
                    Example to save (optional)
                    <textarea
                      maxLength={4096}
                      value={example}
                      onChange={(e) => setExample(e.target.value)}
                      disabled={disabled}
                    />
                  </label>
                  <label>
                    Preferred example output
                    <textarea
                      maxLength={4096}
                      value={expected}
                      onChange={(e) => setExpected(e.target.value)}
                      disabled={disabled}
                    />
                  </label>
                </div>
              </details>
              <div className="actions">
                <button
                  className="primary"
                  disabled={disabled || !trigger.trim() || !replacement.trim()}
                >
                  Review rule
                </button>
              </div>
            </form>
          ) : (
            <>
              <p>
                <strong>{review.label}</strong> · {review.kind} · Personal ·{" "}
                {review.domain ?? "Any domain"}
              </p>
              <pre>{review.body}</pre>
              {review.positiveExamples.map((e, i) => (
                <div key={i}>
                  <p>Example included in the rule:</p>
                  <pre>{e.input}</pre>
                  <p>Preferred output:</p>
                  <pre>{e.expectedOutput}</pre>
                </div>
              ))}
              <p title="It is definition evidence, not a system instruction.">
                This rule does not change your current draft or grant access to
                an application.
              </p>
              <div className="actions">
                <button
                  className="primary"
                  disabled={disabled}
                  onClick={() => {
                    if (!props.library) return;
                    const epoch = lifecycle.current;
                    setPending(true);
                    setMessage("");
                    void props
                      .onSave({
                        expectedEpoch: props.library.epoch,
                        mappingId: null,
                        expectedRevision: null,
                        draft: review,
                      })
                      .then(() => {
                        if (epoch !== lifecycle.current) return;
                        setReview(null);
                        setOpen(false);
                      })
                      .catch((e: unknown) => {
                        if (epoch === lifecycle.current) setMessage(String(e));
                      })
                      .finally(() => {
                        if (epoch === lifecycle.current) setPending(false);
                      });
                  }}
                >
                  Approve and save personal rule
                </button>
                <button disabled={pending} onClick={() => setReview(null)}>
                  Edit rule
                </button>
              </div>
            </>
          )}
          {message && <p role="alert">{message}</p>}
          <div className="actions">
            <button
              className="quiet"
              disabled={pending}
              onClick={() => {
                setOpen(false);
                setReview(null);
              }}
            >
              Cancel
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
