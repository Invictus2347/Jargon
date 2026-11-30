// DOM twin of the native recording pill (src-tauri/native/shell.m, kinds from
// src-tauri/src/pill.rs) so a browser can show every state at its real size.
// Keep geometry, copy and motion in step with the native file.
import { useEffect, useRef, useState, type ReactElement } from "react";
import "./OverlaySurface.css";

/** Frame the preview reserves; the pill itself is 40pt tall and 120-340 wide. */
export const OVERLAY_SIZE = { width: 380, height: 76 };

interface OverlayInput {
  state: string;
  /** 0..1 live input level (listening only). */
  level: number;
  elapsedMs: number;
}

const BARS = 13;
const BAR_MIN = 3;
const BAR_MAX = 24;
const ACTIVE_WIDTH = 150;

type Kind =
  | "hidden"
  | "starting"
  | "listening"
  | "transcribing"
  | "rewriting"
  | "inserted"
  | "copied"
  | "review"
  | "cancelled"
  | "error";

/** Session mode (pill.rs PillMode): picks the bar color. */
type PillMode = "dictate" | "prompt" | "command";
const MODE_COLOR: Record<PillMode, string> = {
  dictate: "var(--pill-dictate)",
  prompt: "var(--pill-prompt)",
  command: "var(--pill-command)",
};

/** "prompt-listening" -> ["prompt", "listening"]; no prefix is plain dictation. */
export function splitMode(state: string): [PillMode, string] {
  for (const mode of ["dictate", "prompt", "command"] as const)
    if (state.startsWith(`${mode}-`))
      return [mode, state.slice(mode.length + 1)];
  return ["dictate", state];
}

/** Preview state name -> native kind and on-pill text (pill.rs PillView::native). */
function pillFor(state: string): { kind: Kind; text: string } {
  switch (splitMode(state)[1]) {
    case "starting":
      return { kind: "starting", text: "" };
    case "loading":
      return { kind: "starting", text: "Loading model" };
    case "listening":
    case "limit":
      return { kind: "listening", text: "" };
    case "transcribing":
      return { kind: "transcribing", text: "" };
    case "rewriting":
      return { kind: "rewriting", text: "" };
    case "inserted":
      return { kind: "inserted", text: "" };
    case "inserted-note":
      return { kind: "inserted", text: "Pasted as spoken (no rewrite)" };
    case "copied":
      return { kind: "copied", text: "Copied" };
    case "copied-reason":
      return {
        kind: "copied",
        text: "Copied. Click where you want it and press ⌘V",
      };
    case "review":
      return { kind: "review", text: "Review in Jargon" };
    case "cancelled":
      return { kind: "cancelled", text: "Cancelled" };
    case "error":
      return { kind: "error", text: "No speech heard" };
    default:
      return { kind: "hidden", text: "" };
  }
}

const CENTER = (BARS - 1) / 2;

/** Same math as pill_frame_tick in shell.m: mirrored from the center, in place. */
function liveGoal(i: number, level: number, t: number): number {
  const d = Math.abs(i - CENTER) / CENTER;
  const envelope = 1 - 0.7 * d ** 1.4;
  const wobble = 0.72 + 0.28 * Math.sin(t * (5.1 + 1.3 * d) + d * 4);
  return (
    BAR_MIN +
    Math.max(0, level) ** 0.6 * envelope * wobble * (BAR_MAX - BAR_MIN)
  );
}

const REWRITE_PERIOD = 1.2;
const REWRITE_MIN = 4;
const REWRITE_MAX = 16;
const SUCCESS_PULSE = 0.36;

const reducedMotion = () =>
  window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;

/** pill_frame_tick goals for the non-listening kinds that move. */
function goalFor(kind: Kind, i: number, t: number, still: boolean): number {
  if (kind === "rewriting") {
    if (still) return 9;
    const w =
      0.5 + 0.5 * Math.sin(2 * Math.PI * (t / REWRITE_PERIOD - i / (BARS - 1)));
    return REWRITE_MIN + w * (REWRITE_MAX - REWRITE_MIN);
  }
  if (kind === "inserted") {
    const d = Math.abs(i - CENTER) / CENTER;
    const envelope = 1 - 0.7 * d ** 1.4;
    const bump = still ? 0 : Math.sin(Math.PI * Math.min(1, t / SUCCESS_PULSE));
    return BAR_MIN + envelope * (4 + 10 * bump);
  }
  return BAR_MIN;
}

function useWave(kind: Kind, level: number): { heights: number[]; t: number } {
  const live = kind === "listening";
  const levelRef = useRef(level);
  useEffect(() => {
    levelRef.current = level;
  }, [level]);
  // A still screenshot of "listening" starts mid-word, not flat.
  const [frame, setFrame] = useState(() => ({
    heights: Array.from({ length: BARS }, (_, i) =>
      live ? liveGoal(i, 0.7, 0.4) : BAR_MIN,
    ),
    t: 0,
  }));
  useEffect(() => {
    const t0 = performance.now();
    let smoothed = live ? 0.7 : 0;
    let shown = Array.from({ length: BARS }, (_, i) =>
      live ? liveGoal(i, 0.7, 0.4) : BAR_MIN,
    );
    const id = window.setInterval(() => {
      const t = (performance.now() - t0) / 1000;
      const target = live ? levelRef.current : 0;
      smoothed += (target - smoothed) * (target > smoothed ? 0.6 : 0.25);
      const still = reducedMotion();
      shown = shown.map((h, i) => {
        if (live) {
          const goal = liveGoal(i, smoothed, t);
          return h + (goal - h) * (goal > h ? 0.55 : 0.2);
        }
        const goal = goalFor(kind, i, t, still);
        const rate =
          kind === "rewriting"
            ? 0.4
            : kind === "inserted"
              ? still
                ? 1
                : 0.5
              : goal > h
                ? 0.55
                : 0.2;
        return h + (goal - h) * rate;
      });
      setFrame({ heights: shown, t });
    }, 1000 / 30);
    return () => window.clearInterval(id);
  }, [live, kind]);
  return frame;
}

function Wave({
  kind,
  level,
  mode,
}: {
  kind: Kind;
  level: number;
  mode: PillMode;
}) {
  const { heights, t } = useWave(kind, level);
  const still = reducedMotion();
  // Inserted: the mode color cross-fades to green in step with the paste.
  const color = kind === "inserted" ? "var(--pill-success)" : MODE_COLOR[mode];
  // shell.m drawRect: starting breathes (1.1s), transcribing sweeps (1.3s).
  const pulse = 0.5 + 0.5 * Math.sin((t * 2 * Math.PI) / 1.1 - Math.PI / 2);
  const sweep = ((t / 1.3) % 1) * 1.6 - 0.3;
  return (
    <div className="jp-wave" aria-hidden>
      {heights.map((h, i) => {
        const u = i / (BARS - 1);
        const d = (u - sweep) / 0.18;
        const opacity =
          kind === "listening"
            ? 0.6 + 0.4 * (1 - Math.abs(u - 0.5) * 2)
            : kind === "starting"
              ? 0.25 + 0.4 * (still ? 0.6 : pulse)
              : kind === "rewriting"
                ? still
                  ? 0.8
                  : 0.55 +
                    0.45 *
                      Math.min(
                        1,
                        Math.max(
                          0,
                          (h - REWRITE_MIN) / (REWRITE_MAX - REWRITE_MIN),
                        ),
                      )
                : kind === "inserted"
                  ? 1
                  : still
                    ? 0.75
                    : 0.35 + 0.65 * Math.exp(-d * d);
        return (
          <i
            key={i}
            style={{ height: Math.max(3, h), opacity, background: color }}
          />
        );
      })}
    </div>
  );
}

const ICONS: Partial<Record<Kind, ReactElement>> = {
  inserted: (
    <svg
      viewBox="0 0 16 16"
      fill="none"
      stroke="var(--pill-success)"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M3.5 8.4 6.6 11.4 12.6 4.6" />
    </svg>
  ),
  copied: (
    <svg
      viewBox="0 0 16 16"
      fill="none"
      stroke="var(--jp-label)"
      strokeWidth="1.4"
      strokeLinejoin="round"
    >
      <rect x="5.2" y="4.2" width="8" height="10" rx="1.8" />
      <path d="M10.8 4.2V3.4a1.6 1.6 0 0 0-1.6-1.6H4.4a1.6 1.6 0 0 0-1.6 1.6v7.2a1.6 1.6 0 0 0 1.6 1.6h.8" />
    </svg>
  ),
  review: (
    <svg
      viewBox="0 0 16 16"
      fill="none"
      stroke="var(--jp-accent)"
      strokeWidth="1.4"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path d="M3.6 2.6h8.8a1.8 1.8 0 0 1 1.8 1.8v5.2a1.8 1.8 0 0 1-1.8 1.8H8l-3 2.6v-2.6H3.6a1.8 1.8 0 0 1-1.8-1.8V4.4a1.8 1.8 0 0 1 1.8-1.8Z" />
      <path d="M5 5.9h6M5 8.2h4" />
    </svg>
  ),
  cancelled: (
    <svg
      viewBox="0 0 16 16"
      fill="none"
      stroke="var(--jp-secondary)"
      strokeWidth="1.8"
      strokeLinecap="round"
    >
      <path d="M4.5 4.5 11.5 11.5M11.5 4.5 4.5 11.5" />
    </svg>
  ),
  error: (
    <svg viewBox="0 0 16 16">
      <path
        fill="var(--jp-orange)"
        d="M6.7 2.2a1.5 1.5 0 0 1 2.6 0l5.4 9.6a1.5 1.5 0 0 1-1.3 2.2H2.6a1.5 1.5 0 0 1-1.3-2.2Z"
      />
      <path
        stroke="#fff"
        strokeWidth="1.6"
        strokeLinecap="round"
        d="M8 5.6v3.6"
      />
      <circle cx="8" cy="11.5" r="0.95" fill="#fff" />
    </svg>
  ),
};

export function OverlaySurface({ state, level, elapsedMs }: OverlayInput) {
  const hidden = pillFor(state).kind === "hidden";
  // Hidden keeps the last content on screen while it animates out, as AppKit does.
  const [last, setLast] = useState(hidden ? "listening" : state);
  const [shows, setShows] = useState(0);
  const [wasHidden, setWasHidden] = useState(hidden);
  if (!hidden && state !== last) setLast(state);
  if (hidden !== wasHidden) {
    setWasHidden(hidden);
    if (!hidden) setShows(shows + 1);
  }
  const shown = hidden ? last : state;
  const { kind, text } = pillFor(shown);
  const mode = splitMode(shown)[0];
  const active =
    kind === "starting" ||
    kind === "listening" ||
    kind === "transcribing" ||
    kind === "rewriting";
  const grouped = active || kind === "inserted";
  const common = {
    className: "jp",
    "data-out": hidden ? "true" : undefined,
    role: "status",
    "aria-label": text || (kind === "rewriting" ? "Working" : kind),
  };
  if (!grouped)
    return (
      <div
        key={shows}
        {...common}
        style={{ minWidth: 120, maxWidth: 340, width: "fit-content" }}
      >
        <div className="jp-done" data-kind={kind} key={kind}>
          {ICONS[kind]}
          <span>{text}</span>
        </div>
      </div>
    );
  const remaining = Math.max(0, 120 - Math.floor(elapsedMs / 1000));
  // Last 20s before the 2:00 cap: the countdown takes the monogram's slot.
  const limit = kind === "listening" && elapsedMs >= 100_000;
  // Reduce Motion: the working bars hold still, so a word says what is happening.
  const trailing =
    kind === "rewriting" && reducedMotion()
      ? "Working"
      : kind === "inserted"
        ? text
        : "";
  if (text && kind === "starting")
    return (
      <div key={shows} {...common} style={{ minWidth: ACTIVE_WIDTH }}>
        <div className="jp-group jp-group--label">
          <i className="jp-mark" aria-hidden />
          <span className="jp-status">{text}</span>
        </div>
      </div>
    );
  return (
    <div
      key={shows}
      {...common}
      style={trailing ? { minWidth: ACTIVE_WIDTH } : { width: ACTIVE_WIDTH }}
    >
      <div className={trailing ? "jp-group jp-group--trailing" : "jp-group"}>
        <span className="jp-slot">
          {kind === "inserted" ? (
            <span className="jp-check">{ICONS.inserted}</span>
          ) : limit ? (
            <span className="jp-timer">
              0:{String(remaining).padStart(2, "0")}
            </span>
          ) : (
            <i className="jp-mark" aria-hidden />
          )}
        </span>
        <Wave kind={kind} level={level} mode={mode} />
        {trailing && <span className="jp-status">{trailing}</span>}
      </div>
    </div>
  );
}
