import { lazy, Suspense, type ReactNode } from "react";
import type {
  CompositionView,
  DictationKey,
  DictationSnapshot,
} from "../generated/contracts";
import { EffectBoundary } from "./EffectBoundary";
import { currentComposition, sameMotionSession } from "./motionState";
import { useMotionPolicy } from "./useMotionPolicy";
import "./Motion.css";

const BorderBeam = lazy(() => import("./BorderEffect"));
const ThinkingOrb = lazy(() => import("./OrbEffect"));
/** Host must supply the accepted native attempt's labels, never mutable preferences. */
interface FrozenProcessingMetadata {
  session: DictationKey;
  sequence: number;
  level: string;
  perspective: string;
  route: string;
  model: string;
}
interface ProcessingIndicatorProps {
  snapshot: DictationSnapshot;
  composition: CompositionView | null;
  frozen?: FrozenProcessingMetadata | null;
  visible: boolean;
  effectsEnabled?: boolean;
  editing?: boolean;
  /** True while selecting Original or result in the containing review. */
  selecting?: boolean;
  children?: ReactNode;
}
export function ProcessingIndicator(props: ProcessingIndicatorProps) {
  const policy = useMotionPolicy(
    props.visible,
    props.editing || props.selecting,
  );
  const view = currentComposition(props.snapshot, props.composition);
  const composing = !props.editing && view?.phase === "composing";
  const working = ["loading_model", "transcribing"].includes(
    props.snapshot.phase,
  );
  const active = composing || working;
  const frozen =
    composing &&
    props.frozen &&
    sameMotionSession(view?.session, props.frozen.session) &&
    view?.sequence === props.frozen.sequence
      ? props.frozen
      : null;
  const status = composing
    ? "Jargonizing"
    : props.snapshot.phase === "transcribing"
      ? "Transcribing on this Mac…"
      : "Loading speech model…";
  if (!props.visible) return null;
  return (
    <div className="jargon-processing-frame" data-opaque={policy.opaque}>
      {active && (
        <div
          className="jargon-processing-status"
          role="status"
          aria-live="polite"
          aria-atomic="true"
        >
          <span className="jargon-processing-icon" aria-hidden="true">
            {policy.animate && props.effectsEnabled !== false ? (
              <EffectBoundary>
                <Suspense fallback={<span className="jargon-static-dot" />}>
                  <ThinkingOrb
                    state={composing ? "composing" : "working"}
                    size={20}
                    theme="light"
                  />
                </Suspense>
              </EffectBoundary>
            ) : (
              <span className="jargon-static-dot" />
            )}
          </span>
          <span>
            {status}
            {frozen && ` · ${frozen.level} · ${frozen.perspective}`}
            {frozen && (
              <small>
                {frozen.route} · {frozen.model}
              </small>
            )}
          </span>
        </div>
      )}
      {composing && policy.animate && props.effectsEnabled !== false && (
        <div className="jargon-motion-decoration" aria-hidden="true">
          <EffectBoundary>
            <Suspense fallback={null}>
              <BorderBeam
                size="line"
                colorVariant="mono"
                theme="light"
                active
                staticColors
                strength={0.22}
              >
                <div className="jargon-processing-shape" />
              </BorderBeam>
            </Suspense>
          </EffectBoundary>
        </div>
      )}
      <div className="jargon-processing-content">{props.children}</div>
    </div>
  );
}
