import { useEffect, useMemo, useRef, useState } from "react";
import type {
  CompositionView,
  DictationSnapshot,
} from "../generated/contracts";
import { validatedReview } from "./motionState";
import { diffRevision } from "./revisionDiff";
import { useMotionPolicy } from "./useMotionPolicy";
import "./Motion.css";

interface RevisionTransitionProps {
  snapshot: DictationSnapshot;
  composition: CompositionView | null;
  /** Exact Original or mapped baseline captured for this native attempt. */
  baseline: string;
  visible: boolean;
  editing?: boolean;
  onSelectionChange?: (selecting: boolean) => void;
}
export function RevisionTransition(props: RevisionTransitionProps) {
  const container = useRef<HTMLDivElement>(null);
  const review =
    props.visible && !props.editing
      ? validatedReview(props.snapshot, props.composition)
      : null;
  const attempt = review?.receipt.identity.attempt_id;
  const [interruptedAttempt, setInterruptedAttempt] = useState<
    string | undefined
  >();
  const interrupted = !!attempt && interruptedAttempt === attempt;
  const policy = useMotionPolicy(props.visible, props.editing || interrupted);
  const text =
    review && ["proposed", "unchanged"].includes(review.result.status)
      ? review.final_text
      : null;
  const diff = useMemo(
    () => (text === null ? null : diffRevision(props.baseline, text)),
    [props.baseline, text],
  );
  const onSelection = useRef(props.onSelectionChange);
  onSelection.current = props.onSelectionChange;
  useEffect(() => {
    if (!props.visible || props.editing) return;
    const update = () => {
      const selection = document.getSelection();
      const node = container.current;
      const selecting =
        !!node &&
        !!selection &&
        !selection.isCollapsed &&
        (node.contains(selection.anchorNode) ||
          node.contains(selection.focusNode));
      if (selecting) setInterruptedAttempt(attempt);
      onSelection.current?.(selecting);
    };
    document.addEventListener("selectionchange", update);
    return () => {
      document.removeEventListener("selectionchange", update);
      onSelection.current?.(false);
    };
  }, [attempt, props.visible, props.editing]);
  if (!props.visible || props.editing || !review || text === null || !diff)
    return null;
  const changed =
    review.result.status === "proposed" && props.baseline !== text;
  const animate = policy.animate && changed && diff.mode === "spans";
  const sources =
    review.result.status === "proposed" ? review.result.used_context_ids : [];
  const mappings =
    review.result.status === "proposed"
      ? review.result.applied_mapping_refs
      : [];
  return (
    <div
      ref={container}
      className="jargon-revision"
      data-animate={animate}
      data-opaque={policy.opaque}
      onPointerDown={() => setInterruptedAttempt(attempt)}
      onKeyDown={() => setInterruptedAttempt(attempt)}
    >
      <p>
        {changed
          ? "Validated result ready for review."
          : "Your wording already works."}
      </p>
      <pre
        className="jargon-revision-text"
        tabIndex={0}
        role="region"
        aria-live="polite"
        aria-atomic="true"
        aria-label="Validated result"
      >
        {diff.mode === "spans"
          ? diff.spans
              .filter((span) => span.kind !== "removed")
              .map((span, index) => (
                <span
                  key={`${attempt}:${index}`}
                  className={
                    span.kind === "added" ? "jargon-revision-added" : undefined
                  }
                >
                  {span.text}
                </span>
              ))
          : text}
      </pre>
      <details>
        <summary>Changes</summary>
        {props.baseline === text ? (
          <p>No wording changes.</p>
        ) : diff.mode === "spans" ? (
          <>
            <p>Removed text is struck through; added text is underlined.</p>
            <pre className="jargon-revision-changes">
              {diff.spans.map((span, index) =>
                span.kind === "removed" ? (
                  <del key={index}>{span.text}</del>
                ) : span.kind === "added" ? (
                  <ins key={index}>{span.text}</ins>
                ) : (
                  <span key={index}>{span.text}</span>
                ),
              )}
            </pre>
          </>
        ) : (
          <p>
            The result is shown without an animated diff. Compare it with
            Original.
          </p>
        )}
      </details>
      <details>
        <summary>Sources</summary>
        {sources.length === 0 && mappings.length === 0 ? (
          <p>No source references were returned with this result.</p>
        ) : (
          <ul>
            {sources.map((id) => (
              <li key={`context:${id}`}>Context reference: {id}</li>
            ))}
            {mappings.map((ref) => (
              <li key={`mapping:${ref.mapping_id}:${ref.version}`}>
                Mapping reference: {ref.mapping_id} · version {ref.version}
              </li>
            ))}
          </ul>
        )}
      </details>
    </div>
  );
}
