// macOS-style segmented control. Radio semantics; arrow keys move selection.
import { useRef, type ReactNode } from "react";

export function Segmented<T extends string>({
  label,
  value,
  options,
  disabled,
  onChange,
}: {
  label: string;
  value: T;
  options: { value: T; label: ReactNode; disabled?: boolean; title?: string }[];
  disabled?: boolean;
  onChange: (value: T) => void;
}) {
  const enabled = options.filter((o) => !o.disabled);
  // Roving tabindex: the selected radio is the tab stop; if none is selected
  // (or the selected one is disabled) the first enabled radio is.
  const tabStop = enabled.some((o) => o.value === value)
    ? value
    : enabled[0]?.value;
  const group = useRef<HTMLDivElement>(null);
  return (
    <div
      ref={group}
      className="segmented"
      role="radiogroup"
      aria-label={label}
      onKeyDown={(e) => {
        if (disabled) return;
        // WAI-ARIA radio group: arrows (either axis) wrap, Home/End jump.
        const at = enabled.findIndex((o) => o.value === value);
        let nextIndex: number;
        if (e.key === "ArrowRight" || e.key === "ArrowDown")
          nextIndex = (at + 1) % enabled.length;
        else if (e.key === "ArrowLeft" || e.key === "ArrowUp")
          nextIndex = (at - 1 + enabled.length) % enabled.length;
        else if (e.key === "Home") nextIndex = 0;
        else if (e.key === "End") nextIndex = enabled.length - 1;
        else return;
        e.preventDefault();
        const next = enabled[nextIndex];
        if (!next) return;
        if (next.value !== value) onChange(next.value);
        // Selection moves focus with it (roving tabindex), or the next arrow
        // press would start from a button that is no longer in the tab order.
        const index = options.findIndex((o) => o.value === next.value);
        group.current
          ?.querySelectorAll<HTMLButtonElement>('[role="radio"]')
          [index]?.focus();
      }}
    >
      {options.map((option) => {
        const checked = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={checked}
            tabIndex={option.value === tabStop ? 0 : -1}
            title={option.title}
            className={checked ? "on" : ""}
            disabled={disabled || option.disabled}
            onClick={() => !checked && onChange(option.value)}
          >
            {option.label}
          </button>
        );
      })}
    </div>
  );
}
