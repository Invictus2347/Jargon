import type {
  CaptureMeter,
  CompositionView,
  DictationKey,
  DictationSnapshot,
} from "../generated/contracts";

export function sameMotionSession(
  left: DictationKey | null | undefined,
  right: DictationKey | null | undefined,
): boolean {
  return (
    !!left &&
    !!right &&
    left.session_id === right.session_id &&
    left.generation === right.generation &&
    left.revision_id === right.revision_id
  );
}

/** Renderer presentation guard only; Rust continues to authorize every action. */
export function currentComposition(
  snapshot: DictationSnapshot,
  view: CompositionView | null,
): CompositionView | null {
  return snapshot.phase === "ready" &&
    sameMotionSession(snapshot.session, view?.session)
    ? view
    : null;
}

export function validatedReview(
  snapshot: DictationSnapshot,
  view: CompositionView | null,
) {
  const current = currentComposition(snapshot, view);
  const review = current?.phase === "review" ? current.review : null;
  return review && sameMotionSession(snapshot.session, review.receipt.identity)
    ? review
    : null;
}

/** Use in the host event subscription before rendering any motion component. */
export function acceptCompositionSequence(
  current: CompositionView | null,
  incoming: CompositionView,
  session: DictationKey | null,
): CompositionView | null {
  if (!sameMotionSession(session, incoming.session)) return current;
  if (
    current &&
    sameMotionSession(current.session, incoming.session) &&
    incoming.sequence <= current.sequence
  )
    return current;
  return incoming;
}

/** Scalar-only meter; never opens a microphone or infers capture lifecycle. */
export class NativeMeterTracker {
  private sequence = -1;
  private sampleTime = -1;
  private receivedAt: number;
  private level = 0;
  private recoveryRequested = false;
  constructor(
    readonly session: DictationKey,
    startedAt: number,
  ) {
    this.receivedAt = startedAt;
  }
  accept(meter: CaptureMeter | null, now: number): boolean {
    if (
      !meter ||
      !sameMotionSession(this.session, meter.session) ||
      !Number.isFinite(meter.sequence) ||
      meter.sequence < 0 ||
      meter.sequence <= this.sequence ||
      !Number.isFinite(meter.sample_timestamp_ms) ||
      meter.sample_timestamp_ms < this.sampleTime ||
      !Number.isFinite(meter.level)
    )
      return false;
    this.sequence = meter.sequence;
    this.sampleTime = meter.sample_timestamp_ms;
    this.receivedAt = now;
    this.level = Math.max(0, Math.min(1, meter.level));
    this.recoveryRequested = false;
    return true;
  }
  read(now: number): number {
    const age = Math.max(0, now - this.receivedAt);
    return age <= 200
      ? this.level
      : this.level * Math.max(0, 1 - (age - 200) / 200);
  }
  takeRecoveryRequest(now: number): boolean {
    if (now - this.receivedAt <= 500 || this.recoveryRequested) return false;
    this.recoveryRequested = true;
    return true;
  }
}
