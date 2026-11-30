// Small visual pieces shared by the first-run steps.
import {
  useEffect,
  useMemo,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { MODES } from "./modes";
import { shortcutParts, spokenShortcut } from "./shortcut";

export function reducedMotion() {
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

export function Wordmark() {
  return (
    <div className="fr-wordmark">
      <svg viewBox="0 0 108 108" width="30" height="30" aria-hidden="true">
        <g fill="currentColor">
          <path d="M8 8H31V16H19V86H31V94H8Z" />
          <path d="M100 8H77V16H89V86H77V94H100Z" />
          <path d="M49 40C55 39 60 37 64 34V75C64 90 54 99 38 99V87C45 87 49 83 49 75Z M57 9C64 9 68 14 67 20C65 28 56 34 47 33C51 30 55 27 55 24C49 23 47 19 48 15C49 11 53 9 57 9Z" />
        </g>
      </svg>
      <span>jargon</span>
    </div>
  );
}

/** A tiny generic app window: the place dictated words land. */
export function AppWindow(props: {
  title: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className={`fr-window ${props.className ?? ""}`}>
      <div className="fr-window-bar" aria-hidden="true">
        <i />
        <i />
        <i />
        <span>{props.title}</span>
      </div>
      {props.children}
    </div>
  );
}

export function SuccessCheck({ size = 72 }: { size?: number }) {
  return (
    <svg
      className="fr-check"
      viewBox="0 0 72 72"
      width={size}
      height={size}
      aria-hidden="true"
    >
      <circle cx="36" cy="36" r="33" />
      <path d="M22 37.5l9.5 9.5L51 27" />
    </svg>
  );
}

/** Circular download progress for the speech model. */
export function ProgressRing({
  fraction,
  label,
}: {
  fraction: number;
  label: string;
}) {
  const r = 54;
  const c = 2 * Math.PI * r;
  return (
    <div className="fr-ring">
      <svg viewBox="0 0 128 128" width="128" height="128" aria-hidden="true">
        <circle className="fr-ring-track" cx="64" cy="64" r={r} />
        <circle
          className="fr-ring-fill"
          cx="64"
          cy="64"
          r={r}
          strokeDasharray={c}
          strokeDashoffset={c * (1 - Math.min(1, Math.max(0, fraction)))}
        />
      </svg>
      <span className="fr-ring-label">{label}</span>
    </div>
  );
}

/** The shortcut as keycaps: one demo press on arrival, then they follow a real hold. */
export function KeyPressDemo({
  shortcut,
  held,
}: {
  shortcut: string | null | undefined;
  held: boolean;
}) {
  const shown = shortcut || MODES[0].defaultShortcut;
  const keys = shortcutParts(shown, "mac");
  return (
    <div className="fr-press-demo" data-held={held}>
      <span
        className="fr-keycaps"
        role="img"
        aria-label={spokenShortcut(shown, "mac")}
      >
        {keys.map((key, i) => (
          <kbd
            key={`${key}-${i}`}
            className={key.length > 1 ? "fr-key fr-key-wide" : "fr-key"}
            style={{ "--i": i } as CSSProperties}
          >
            {key}
          </kbd>
        ))}
      </span>
      {held && (
        <span className="fr-mini-pill" aria-hidden="true">
          <i className="fr-wave">
            <b />
            <b />
            <b />
            <b />
            <b />
          </i>
          Listening
        </span>
      )}
    </div>
  );
}

/** The finale burst: a ring flash plus two waves of confetti that fall. */
export function Confetti() {
  const pieces = useMemo(
    () =>
      Array.from({ length: 44 }, (_, i) => {
        // Two side fans, so nothing lands on the headline or hotkey copy.
        const side = i % 2 ? 1 : -1;
        const spread = ((i * 37) % 100) / 100;
        return {
          x: side * (300 + spread * 220),
          y: -120 + ((i * 53) % 260),
          r: ((i * 53) % 720) - 360,
          delay: (i % 2) * 140 + (i % 5) * 16,
          tone: i % 4,
          shape: i % 3,
        };
      }),
    [],
  );
  return (
    <div className="fr-confetti" aria-hidden="true">
      <span className="fr-flash" />
      {pieces.map((p, i) => (
        <i
          key={i}
          data-tone={p.tone}
          data-shape={p.shape}
          style={
            {
              "--x": `${p.x}px`,
              "--y": `${p.y}px`,
              "--r": `${p.r}deg`,
              animationDelay: `${p.delay}ms`,
            } as CSSProperties
          }
        />
      ))}
    </div>
  );
}

/** What Accessibility unlocks: words landing in another app's text field. */
export function TypingPreview({
  granted,
  title,
  text: TYPED,
}: {
  granted: boolean;
  title: string;
  text: string;
}) {
  const still = reducedMotion();
  const [n, setN] = useState(still || granted ? TYPED.length : 0);
  useEffect(() => {
    if (still || granted) {
      setN(TYPED.length);
      return;
    }
    let i = 0;
    const timer = window.setInterval(() => {
      i = i >= TYPED.length + 40 ? 0 : i + 1;
      setN(Math.min(i, TYPED.length));
    }, 45);
    return () => window.clearInterval(timer);
  }, [still, granted, TYPED]);
  return (
    <div
      className="fr-preview fr-window"
      data-granted={granted}
      aria-hidden="true"
    >
      <div className="fr-window-bar">
        <i />
        <i />
        <i />
        <span>{title}</span>
      </div>
      <div className="fr-window-field">
        {TYPED.slice(0, n)}
        {granted ? (
          <span className="fr-window-check">
            <SuccessCheck size={22} />
          </span>
        ) : (
          <i className="fr-caret" />
        )}
      </div>
    </div>
  );
}

const ICONS = {
  mic: (
    <>
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5.5 11a6.5 6.5 0 0013 0M12 17.5V21M8.5 21h7" />
    </>
  ),
  cursor: (
    <>
      <rect x="3" y="6" width="18" height="12" rx="3" />
      <path d="M8 9.5v5M6.5 9.5h3M6.5 14.5h3" />
      <path d="M12.5 12h5" opacity="0.45" />
    </>
  ),
  key: (
    <>
      <circle cx="8" cy="15" r="4" />
      <path d="M11 12l9-9M17 6l3 3M14.5 8.5l2 2" />
    </>
  ),
  chat: (
    <>
      <path d="M4 5.5h16v10H9l-5 4z" />
      <path d="M8.5 10.5h7" />
    </>
  ),
  terminal: (
    <>
      <rect x="3" y="4.5" width="18" height="15" rx="3" />
      <path d="M7 10l3 2.5L7 15M12.5 15h4" />
    </>
  ),
  laptop: (
    <>
      <rect x="5" y="5" width="14" height="10" rx="1.5" />
      <path d="M3 18.5h18" />
      <path d="M10 10h4" />
    </>
  ),
  relaunch: (
    <>
      <path d="M19.5 12a7.5 7.5 0 11-2.2-5.3" />
      <path d="M19.5 4.5v4h-4" />
    </>
  ),
};
export type IconName = keyof typeof ICONS;
export function Glyph({ name, size = 22 }: { name: IconName; size?: number }) {
  return (
    <svg
      className="fr-glyph"
      viewBox="0 0 24 24"
      width={size}
      height={size}
      aria-hidden="true"
    >
      {ICONS[name]}
    </svg>
  );
}
export function StepIcon({ name }: { name: IconName }) {
  return (
    <div className="fr-hero-icon" aria-hidden="true">
      <svg viewBox="0 0 24 24" width="34" height="34">
        {ICONS[name]}
      </svg>
    </div>
  );
}
