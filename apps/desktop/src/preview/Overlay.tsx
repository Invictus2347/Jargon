// Mock overlay frame: the pill where macOS draws it, bottom center above the
// Dock, at real size (zoom scales the whole desktop crop).
import { useEffect, useState } from "react";
import { OVERLAY_SIZE, OverlaySurface, splitMode } from "./OverlaySurface";
import { scenario } from "./scenario";

// overlay=demo: one full dictation, then the pill hides itself (pill.rs timings).
// prompt-demo / command-demo add the model's working state before the paste.
// The preview's "inserted" is scripted; natively only a confirmed paste sends it.
function demoSteps(initial: string): [string, number][] | null {
  const [mode, state] = splitMode(initial);
  if (state !== "demo") return null;
  const steps: [string, number][] = [
    ["starting", 350],
    ["listening", 3200],
    ["transcribing", 700],
  ];
  if (mode !== "dictate") steps.push(["rewriting", 2400]);
  steps.push(["inserted", 1000], ["idle", 1500]);
  return steps.map(([s, ms]) => [s === "idle" ? s : `${mode}-${s}`, ms]);
}

function useDemoState(initial: string): string {
  const [state, setState] = useState(
    () => demoSteps(initial)?.[0][0] ?? initial,
  );
  useEffect(() => {
    const steps = demoSteps(initial);
    if (!steps) return;
    let step = 0;
    let id = 0;
    const next = () => {
      setState(steps[step][0]);
      id = window.setTimeout(next, steps[step][1]);
      step = (step + 1) % steps.length;
    };
    next();
    return () => window.clearTimeout(id);
  }, [initial]);
  return state;
}

export function OverlayPage() {
  const requested = scenario.overlay ?? "idle";
  const state = useDemoState(requested);
  const [t, setT] = useState(0);
  const base = splitMode(state)[1];
  const listening = base === "listening" || base === "limit";
  useEffect(() => {
    if (!listening) return;
    const t0 = performance.now();
    const id = window.setInterval(() => setT(performance.now() - t0), 33);
    return () => window.clearInterval(id);
  }, [listening]);
  // "limit" shows the last-20-seconds countdown before the 2:00 cap.
  const elapsedMs = base === "limit" ? 104_000 + t : listening ? 3000 + t : 0;
  const level = listening
    ? Math.max(
        0.04,
        Math.min(
          1,
          0.45 +
            0.3 * Math.sin(elapsedMs / 190) +
            0.2 * Math.sin(elapsedMs / 67) * Math.sin(elapsedMs / 900),
        ),
      )
    : 0;
  const z = scenario.zoom;
  const width = OVERLAY_SIZE.width + 120;
  return (
    <div
      data-preview-overlay={requested}
      style={{
        minHeight: "100vh",
        display: "grid",
        placeItems: "center",
        background: "#1d1f21",
      }}
    >
      <div style={{ width: width * z, height: 150 * z }}>
        <div
          style={{
            position: "relative",
            width,
            height: 150,
            transform: `scale(${z})`,
            transformOrigin: "top left",
            overflow: "hidden",
            background:
              "radial-gradient(120% 140% at 20% 0%,#9fb4c7 0%,#c9b6a0 55%,#7f927a 100%)",
          }}
        >
          {/* Dock: the pill sits 14pt above it (PILL_GAP in shell.m). */}
          <div
            style={{
              position: "absolute",
              left: 40,
              right: 40,
              bottom: 4,
              height: 34,
              borderRadius: 12,
              background: "rgba(255,255,255,.28)",
              boxShadow: "inset 0 0 0 .5px rgba(255,255,255,.4)",
            }}
          />
          <div
            style={{
              position: "absolute",
              left: 0,
              right: 0,
              bottom: 38 + 14,
              display: "flex",
              justifyContent: "center",
            }}
          >
            <OverlaySurface state={state} level={level} elapsedMs={elapsedMs} />
          </div>
        </div>
      </div>
    </div>
  );
}
