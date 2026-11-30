import type { VersionRef } from "./mappingTypes";
import type { CodePhraseResult } from "./codePhraseTypes";
import "./CodePhrases.css";
interface CodePhraseReviewProps {
  result: CodePhraseResult;
  preview?: boolean;
  busy?: boolean;
  onChoose?: (version: VersionRef) => void;
}
/** Present actual native results. The host validates the session key and frozen version choice. */
export function CodePhraseReview({
  result,
  preview = false,
  busy = false,
  onChoose,
}: CodePhraseReviewProps) {
  return (
    <section
      className="code-phrase-review"
      aria-label={preview ? "Code phrase preview" : "Code phrase review"}
    >
      <h3>
        {result.outcome === "conflict"
          ? "Which one did you mean?"
          : result.outcome === "review"
            ? preview
              ? "This is what would be typed"
              : "Ready to review"
            : "Nothing changed"}
      </h3>
      {result.outcome === "unchanged" && (
        <p>
          No code phrase matched. Check the exact words, that it is turned on,
          and the options above.
        </p>
      )}
      {result.outcome === "conflict" && (
        <p role="alert">
          More than one saved phrase matches. Nothing is typed until you pick
          one.
        </p>
      )}
      <details>
        <summary>What you said</summary>
        <pre>{result.original}</pre>
      </details>
      {result.outcome !== "conflict" && (
        <pre className="code-phrase-body">{result.mappedText}</pre>
      )}
      {result.candidates.map((candidate) => (
        <article
          key={candidate.version.versionId}
          className="code-phrase-candidate"
        >
          <h4>{candidate.label}</h4>
          <p>
            Say <strong>{candidate.alias}</strong>
            {candidate.domain ? ` · ${candidate.domain}` : ""}
          </p>
          {(result.outcome === "conflict" || candidate.kind === "meaning") && (
            <>
              <p>
                {candidate.kind === "meaning"
                  ? "Background only, never typed out"
                  : "Full text"}
              </p>
              <pre>{candidate.body}</pre>
            </>
          )}
          <details>
            <summary>Details</summary>
            <p className="code-phrase-identity">
              Edit {candidate.version.revision}
            </p>
          </details>
          {result.outcome === "conflict" && onChoose && (
            <button
              type="button"
              disabled={busy}
              onClick={() => onChoose(candidate.version)}
            >
              Choose {candidate.label}
            </button>
          )}
        </article>
      ))}
      {result.mustReview && (
        <p>
          {preview ? "Preview only. " : "Check it first. "}This is saved text.
          Nothing was looked up or run.
        </p>
      )}
    </section>
  );
}
