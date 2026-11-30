// A modal dialog shell with the focus behavior assistive tech expects: focus
// moves in on open, Tab/Shift-Tab wrap inside, Escape asks to close, and focus
// returns to the control that opened it. Visuals stay with the caller's class.
import { useEffect, useRef, type ReactNode } from "react";

const FOCUSABLE = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "summary",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

// Open dialogs, innermost last: only the topmost one traps keys.
const open: HTMLElement[] = [];

function focusable(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (el) => !el.hidden && el.getClientRects().length > 0,
  );
}

export function ModalDialog({
  className,
  label,
  labelledBy,
  onEscape,
  children,
}: {
  className?: string;
  /** Accessible name when there is no visible title element. */
  label?: string;
  labelledBy?: string;
  onEscape: () => void;
  children: ReactNode;
}) {
  const root = useRef<HTMLDivElement>(null);
  const escape = useRef(onEscape);
  escape.current = onEscape;
  useEffect(() => {
    const dialog = root.current;
    if (!dialog) return;
    const opener = document.activeElement as HTMLElement | null;
    // Prefer an explicit autofocus target, then the first control, else the
    // dialog itself so Tab still starts inside it.
    const first =
      dialog.querySelector<HTMLElement>("[data-autofocus]") ??
      focusable(dialog)[0] ??
      dialog;
    open.push(dialog);
    first.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (open[open.length - 1] !== dialog) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        escape.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusable(dialog);
      if (items.length === 0) {
        event.preventDefault();
        return;
      }
      const head = items[0];
      const tail = items[items.length - 1];
      const at = document.activeElement;
      if (!dialog.contains(at)) {
        event.preventDefault();
        head.focus();
      } else if (event.shiftKey && (at === head || at === dialog)) {
        event.preventDefault();
        tail.focus();
      } else if (!event.shiftKey && at === tail) {
        event.preventDefault();
        head.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("keydown", onKeyDown, true);
      const at = open.indexOf(dialog);
      if (at >= 0) open.splice(at, 1);
      if (opener && opener.isConnected) opener.focus();
    };
  }, []);
  return (
    <div
      ref={root}
      className={className}
      role="dialog"
      aria-modal="true"
      aria-label={labelledBy ? undefined : label}
      aria-labelledby={labelledBy}
      tabIndex={-1}
      onClick={(event) => event.stopPropagation()}
    >
      {children}
    </div>
  );
}
