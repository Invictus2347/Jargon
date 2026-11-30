import { useState, type ReactNode } from "react";
import type { CompositionReviewData } from "./compositionTypes";
import { receiptRoleLabel } from "./roles";
import "./Composition.css";
export type { CompositionReviewData } from "./compositionTypes";
interface CompositionReviewProps {
  original: string;
  originalContent?: ReactNode;
  resultContent?: ReactNode;
  activityStatusProvided?: boolean;
  review: CompositionReviewData | null;
  busy?: boolean;
  error?: string | null;
  canCompose: boolean;
  onCompose: () => Promise<void>;
  onCancel: () => Promise<void>;
  onEdit: () => Promise<void>;
  onRetry: () => Promise<void>;
  onRecompose: () => Promise<void>;
  onCopyOriginal: () => Promise<void>;
  onCopyResult: () => Promise<void>;
  onKeepOriginal: () => Promise<void>;
  onChoose: (choiceId: string) => Promise<void>;
}
const label = (text: string) => text.replaceAll("_", " ");
/** Native validated UTF-8 spans are converted without slicing JS surrogate pairs. */
function annotatedText(
  text: string,
  spans: CompositionReviewData["addition_spans"],
) {
  const bytes = new TextEncoder().encode(text);
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let cursor = 0;
  const parts = [];
  try {
    for (const span of [...spans].sort((a, b) => a.start_utf8 - b.start_utf8)) {
      if (
        span.start_utf8 < cursor ||
        span.end_utf8 > bytes.length ||
        span.end_utf8 <= span.start_utf8
      )
        return text;
      parts.push(decoder.decode(bytes.slice(cursor, span.start_utf8)));
      parts.push(
        <mark key={span.addition_id} title="Suggested addition">
          {decoder.decode(bytes.slice(span.start_utf8, span.end_utf8))}
        </mark>,
      );
      cursor = span.end_utf8;
    }
    parts.push(decoder.decode(bytes.slice(cursor)));
    return parts;
  } catch {
    return text;
  }
}
export function CompositionReview(props: CompositionReviewProps) {
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const disabled = pending || props.busy;
  const review = props.review;
  const result = review?.result;
  async function act(action: () => Promise<void>, success?: string) {
    setPending(true);
    setFailure(null);
    setNotice(null);
    try {
      await action();
      if (success) setNotice(success);
    } catch {
      setFailure(
        "The operation could not be completed. Your Original is still available.",
      );
    } finally {
      setPending(false);
    }
  }
  return (
    <section
      className="composition-panel"
      aria-labelledby="composition-review-heading"
    >
      <h2 id="composition-review-heading" className="sr-only">
        Rewrite
      </h2>
      <div
        className="composition-status"
        role={props.activityStatusProvided ? undefined : "status"}
        aria-live={props.activityStatusProvided ? "off" : "polite"}
      >
        {props.busy
          ? "Composing with your connected model…"
          : notice ||
            (result ? `Result: ${label(result.status)}` : "Ready to compose.")}
      </div>
      <div className="composition-columns">
        <section
          className="composition-card"
          aria-labelledby="composition-original"
        >
          <header>
            <h3 id="composition-original">Original</h3>
            <button
              className="quiet"
              disabled={pending}
              onClick={() => {
                void act(props.onCopyOriginal, "Original copied.");
              }}
            >
              Copy Original
            </button>
          </header>
          {props.originalContent ?? <pre>{props.original}</pre>}
        </section>
        <section
          className="composition-card"
          aria-labelledby="composition-result"
        >
          <header>
            <h3 id="composition-result">
              {result?.status === "unchanged" ? "Unchanged" : "Proposed result"}
            </h3>
            {review?.final_text != null && (
              <button
                className="quiet"
                disabled={disabled}
                onClick={() => {
                  void act(props.onCopyResult, "Reviewed result copied.");
                }}
              >
                Copy result
              </button>
            )}
          </header>
          {review?.final_text !== null && review?.final_text !== undefined ? (
            (props.resultContent ?? (
              <pre>
                {annotatedText(review.final_text, review.addition_spans)}
              </pre>
            ))
          ) : (
            <p className="composition-empty">
              {props.busy
                ? "The complete result will appear after validation."
                : "Compose to see a rewrite here."}
            </p>
          )}
          {result?.status === "unchanged" && <p>{label(result.reason_code)}</p>}
          {result?.status === "unavailable" && (
            <p>
              The model could not compose this request:{" "}
              {label(result.reason_code)}. You can keep your Original.
            </p>
          )}
          {result?.status === "needs_choice" && (
            <div>
              <h4>{result.question}</h4>
              <div className="composition-choices">
                {review?.choices.map(([id, text]) => (
                  <button
                    disabled={disabled}
                    key={id}
                    onClick={() => {
                      void act(() => props.onChoose(id));
                    }}
                  >
                    {text}
                  </button>
                ))}
              </div>
            </div>
          )}
        </section>
      </div>
      {review && (
        <p className="composition-metadata footnote">
          {label(review.receipt.intent)} · {label(review.receipt.level)} · Role:{" "}
          {receiptRoleLabel(review.receipt)}
          {review.receipt.resolved_perspective
            ? ` → ${label(review.receipt.resolved_perspective)}`
            : ""}
        </p>
      )}
      {review && review.receipt.material_flags.length > 0 && (
        <section className="composition-notice">
          <h3>Check these changes</h3>
          <ul>
            {review.receipt.material_flags.map((flag, index) => (
              <li key={index}>{label(flag)}</li>
            ))}
          </ul>
        </section>
      )}
      {result?.status === "proposed" && (
        <>
          <p
            className="composition-notice"
            title="A validated format does not guarantee preserved meaning."
          >
            Review this proposal against your Original.
          </p>
          {result.change_categories.length > 0 && (
            <p>Changes: {result.change_categories.map(label).join(", ")}</p>
          )}
          {result.additions.length > 0 && (
            <section>
              <h3>Suggested additions</h3>
              <ul>
                {result.additions.map((addition) => (
                  <li key={addition.id}>
                    <strong>{addition.text}</strong> — {addition.rationale}
                  </li>
                ))}
              </ul>
            </section>
          )}
          {result.assumptions.length > 0 && (
            <section>
              <h3>Assumptions</h3>
              <ul>
                {result.assumptions.map((text, i) => (
                  <li key={i}>{text}</li>
                ))}
              </ul>
            </section>
          )}
          {result.warnings.length > 0 && (
            <section>
              <h3>Warnings</h3>
              <ul>
                {result.warnings.map((text, i) => (
                  <li key={i}>{text}</li>
                ))}
              </ul>
            </section>
          )}
          {result.capability_suggestions.length > 0 && (
            <section>
              <h3>Suggested capabilities</h3>
              <p>Suggestions for the destination; nothing has been run.</p>
              <ul>
                {result.capability_suggestions.map((item, i) => (
                  <li key={i}>
                    {item.capability_id}: {item.reason}
                  </li>
                ))}
              </ul>
            </section>
          )}
        </>
      )}
      {(props.error || failure) && (
        <p className="composition-error" role="alert">
          {props.error || failure}
        </p>
      )}
      <div className="composition-actions">
        {props.busy ? (
          <button
            onClick={() => {
              void props
                .onCancel()
                .catch(() => setFailure("Could not cancel composition."));
            }}
          >
            Cancel composition
          </button>
        ) : (
          <>
            {!review && !props.error && (
              <button
                className="primary"
                disabled={disabled || !props.canCompose}
                onClick={() => {
                  void act(props.onCompose);
                }}
              >
                Compose
              </button>
            )}
            {props.error && (
              <button
                className="primary"
                disabled={disabled || !props.canCompose}
                onClick={() => {
                  void act(props.onRetry);
                }}
              >
                Retry
              </button>
            )}
            {review && (
              <button
                className="primary"
                disabled={disabled || !props.canCompose}
                onClick={() => {
                  void act(props.onRecompose);
                }}
              >
                Recompose from Original
              </button>
            )}
            <button
              disabled={disabled}
              onClick={() => {
                void act(props.onEdit);
              }}
            >
              Edit
            </button>
            <button
              disabled={disabled}
              onClick={() => {
                void act(props.onKeepOriginal);
              }}
            >
              Keep Original
            </button>
          </>
        )}
      </div>
    </section>
  );
}
