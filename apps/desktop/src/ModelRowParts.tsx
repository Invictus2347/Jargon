// Pieces of a model row shared by the speech and the local rewriting model lists.
import { useEffect, useState } from "react";
import { visibleModelName } from "./modelLabel";

const icon = {
  width: 14,
  height: 14,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.5,
  strokeLinecap: "round" as const,
  strokeLinejoin: "round" as const,
  "aria-hidden": true,
};
export const Check = () => (
  <svg {...icon}>
    <path d="m3.5 8.5 3 3 6-7" />
  </svg>
);
export const Close = () => (
  <svg {...icon}>
    <path d="m4 4 8 8M12 4l-8 8" />
  </svg>
);
const Trash = () => (
  <svg {...icon}>
    <path d="M3 4.5h10M6.5 4.5V3h3v1.5M5 4.5l.5 8h5l.5-8" />
  </svg>
);

/** The one "this is the model in use" badge, in every model list. */
export function InUseBadge() {
  return (
    <span className="badge positive">
      <Check /> In use
    </span>
  );
}

/** The one delete control: a trash icon, then a second click to confirm. */
export function DeleteButton({
  name,
  disabled,
  onDelete,
}: {
  name: string;
  disabled?: boolean;
  onDelete: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  useEffect(() => {
    if (disabled) setConfirming(false);
  }, [disabled]);
  return confirming ? (
    <button
      className="destructive"
      disabled={disabled}
      autoFocus
      onBlur={() => setConfirming(false)}
      onClick={() => {
        setConfirming(false);
        onDelete();
      }}
    >
      Delete
    </button>
  ) : (
    <button
      className="model-icon"
      aria-label={`Delete ${name}`}
      disabled={disabled}
      onClick={() => setConfirming(true)}
    >
      <Trash />
    </button>
  );
}

export function ModelName({
  name,
  recommended,
}: {
  name: string;
  recommended: boolean;
}) {
  return (
    <span className="model-name">
      {visibleModelName(name)}
      {recommended && <span className="badge model-badge">Recommended</span>}
    </span>
  );
}

export function Meter({ label, value }: { label: string; value: number }) {
  return (
    <span className={`model-meter model-meter-${label.toLowerCase()}`}>
      <span>{label}</span>
      <span
        className="meter-track"
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={value}
      >
        <span className="meter-fill" style={{ width: `${value}%` }} />
      </span>
    </span>
  );
}

/** A download bar; `fraction` null while the size is unknown. */
export function ModelProgress({
  name,
  fraction,
}: {
  name: string;
  fraction: number | null;
}) {
  return (
    <span
      className="model-progress"
      role="progressbar"
      aria-label={`${name} progress`}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={fraction === null ? undefined : Math.round(fraction * 100)}
      data-indeterminate={fraction === null}
    >
      <span style={{ transform: `scaleX(${fraction ?? 1})` }} />
    </span>
  );
}
