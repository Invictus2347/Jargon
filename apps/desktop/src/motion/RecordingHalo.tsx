import { lazy, Suspense, useEffect, useRef } from "react";
import type { CaptureMeter, DictationSnapshot } from "../generated/contracts";
import { EffectBoundary } from "./EffectBoundary";
import { NativeMeterTracker } from "./motionState";
import { useMotionPolicy } from "./useMotionPolicy";
import { useSessionKey } from "../useSessionKey";
import "./Motion.css";

const VoiceBeam = lazy(() => import("./VoiceEffect"));
interface RecordingHaloProps {
  snapshot: DictationSnapshot;
  /** Native sample with browser receipt time, captured in the host listener/ref. */
  getMeter: () => { sample: CaptureMeter; receivedAt: number } | null;
  /** Rehydrate native state once per stale streak; never infer that capture stopped. */
  onRequestSnapshot: () => void;
  visible: boolean;
  /** Host can disable decoration if its native performance gate is not met. */
  effectsEnabled?: boolean;
}
export function RecordingHalo(props: RecordingHaloProps) {
  const policy = useMotionPolicy(props.visible);
  const meter = useRef<HTMLMeterElement>(null);
  const level = useRef(0);
  const callbacks = useRef(props);
  callbacks.current = props;
  const recording =
    props.visible &&
    props.snapshot.phase === "recording" &&
    !!props.snapshot.session;
  const session = useSessionKey(props.snapshot.session);
  useEffect(() => {
    level.current = 0;
    if (meter.current) meter.current.value = 0;
    if (!recording || policy.hidden || !session) return;
    const tracker = new NativeMeterTracker(session, performance.now());
    const update = () => {
      const now = performance.now();
      const packet = callbacks.current.getMeter();
      if (
        packet &&
        Number.isFinite(packet.receivedAt) &&
        packet.receivedAt <= now
      )
        tracker.accept(packet.sample, packet.receivedAt);
      level.current = tracker.read(now);
      if (meter.current) meter.current.value = level.current;
      if (tracker.takeRecoveryRequest(now))
        callbacks.current.onRequestSnapshot();
    };
    update();
    // ≤30Hz presentation sampling; the vendor reads this scalar through a getter.
    const timer = window.setInterval(update, 34);
    return () => {
      window.clearInterval(timer);
      level.current = 0;
    };
  }, [recording, policy.hidden, session]);
  if (!recording) return null;
  return (
    <div className="jargon-recording-halo" data-opaque={policy.opaque}>
      {policy.animate && props.effectsEnabled !== false && (
        <div className="jargon-motion-decoration" aria-hidden="true">
          <EffectBoundary>
            <Suspense fallback={null}>
              <VoiceBeam
                type="pill"
                theme="light"
                level={() => level.current}
                active
                staticColors
                colors={[
                  "#1C3D33",
                  "#97AAA0",
                  "#1C3D33",
                  "#97AAA0",
                  "#1C3D33",
                  "#97AAA0",
                  "#1C3D33",
                ]}
                bandColors={{
                  core: "#1C3D33",
                  above: "#97AAA0",
                  mid: "#1C3D33",
                  below: "#97AAA0",
                }}
                bands={false}
                distortion={0}
                flow={0}
                idle={0}
                strength={0.35}
                attack={0.08}
                release={0.18}
                processing={false}
              >
                <div className="jargon-halo-shape" />
              </VoiceBeam>
            </Suspense>
          </EffectBoundary>
        </div>
      )}
      <img src="/brand/monogram.svg" alt="" width="24" height="24" />
      <span>Recording</span>
      <meter
        ref={meter}
        min={0}
        max={1}
        defaultValue={0}
        aria-label="Microphone input level"
      />
    </div>
  );
}
