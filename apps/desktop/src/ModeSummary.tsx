import type { ReactNode } from "react";
import { Keycaps } from "./ShortcutRecorder";
import { shortcutParts, spokenShortcut } from "./shortcut";
import {
  COMMAND_SCREEN_HINT,
  MODES,
  MODE_NEEDS,
  PILL_RESULT_NOTE,
  type ModeInfo,
  type ModeShortcuts,
} from "./modes";
import "./ModeSummary.css";

/**
 * The three modes in one list: colour dot (the recording pill's bar colour),
 * name, what it does, and its hotkey. First run shows it read-only; Settings >
 * Shortcuts passes `renderKey` to put a recorder where the keycaps are, so the
 * words and the keys are never written twice.
 */
export function ModeSummary({
  shortcuts,
  renderKey,
  showNeeds = true,
  showPillNote = true,
  className = "",
  variant = "card",
  label = "The three modes",
  commandSetup,
  compact = false,
  inactive,
}: {
  shortcuts: ModeShortcuts;
  renderKey?: (mode: ModeInfo) => ReactNode;
  showNeeds?: boolean;
  showPillNote?: boolean;
  className?: string;
  variant?: "card" | "firstrun";
  label?: string;
  /** Adds a "Set up Command" button that opens the Command screen-access section. */
  commandSetup?: { ready: boolean; onOpen: () => void };
  /** Settings: one line per mode, the rest behind a More disclosure. */
  compact?: boolean;
  /** Modes whose shortcut is set but not registered with macOS. */
  inactive?: Partial<Record<ModeInfo["id"], boolean>>;
}) {
  return (
    <>
      <ul
        className={`mode-summary ${className}`}
        data-variant={variant}
        aria-label={label}
      >
        {MODES.map((mode) => {
          const value = shortcuts[mode.id];
          const needs = showNeeds ? MODE_NEEDS[mode.id] : null;
          return (
            <li key={mode.id} className="mode-item" data-mode={mode.id}>
              <span
                className="mode-dot"
                data-mode={mode.id}
                aria-hidden="true"
              />
              <span className="mode-text">
                <strong>{mode.name}</strong>
                <span className="mode-blurb">
                  {compact ? mode.short : mode.blurb}
                </span>
                {inactive?.[mode.id] && (
                  <span className="mode-warning" role="status">
                    Not active. Another app may be using it. Click to choose
                    another.
                  </span>
                )}
                {compact
                  ? (needs || mode.blurb !== mode.short) && (
                      <details className="inline-more">
                        <summary>More</summary>
                        {mode.blurb !== mode.short && <p>{mode.blurb}</p>}
                        {needs && (
                          <p>
                            {needs}
                            {mode.id === "command" &&
                              ` ${COMMAND_SCREEN_HINT.settings}`}
                          </p>
                        )}
                      </details>
                    )
                  : needs && (
                      <span className="mode-needs">
                        {needs}
                        {mode.id === "command" &&
                          ` ${COMMAND_SCREEN_HINT[variant === "firstrun" ? "firstrun" : "settings"]}`}
                      </span>
                    )}
                {mode.id === "command" && commandSetup && (
                  <button
                    type="button"
                    className="mode-setup"
                    onClick={commandSetup.onOpen}
                  >
                    {commandSetup.ready ? "Command settings" : "Set up Command"}
                  </button>
                )}
              </span>
              <span className="mode-key">
                {renderKey ? (
                  renderKey(mode)
                ) : value ? (
                  <span
                    role="img"
                    aria-label={`${mode.name} shortcut: ${spokenShortcut(value, "mac")}`}
                  >
                    <Keycaps parts={shortcutParts(value, "mac")} />
                  </span>
                ) : (
                  <span className="mode-unset">Not set</span>
                )}
              </span>
            </li>
          );
        })}
      </ul>
      {showPillNote && (
        <p className="mode-pill-note">
          <span className="mode-dot" data-mode="success" aria-hidden="true" />
          {PILL_RESULT_NOTE}
        </p>
      )}
    </>
  );
}
