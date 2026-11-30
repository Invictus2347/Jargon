// Setup health: live readiness checks, grouped like System Settings.
import { Icon } from "../Icons";
import { Fragment, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AppState } from "../useAppState";
import {
  healthRows,
  healthSummary,
  type FixTarget,
  type HealthRow,
} from "../setupHealth";
import {
  ACCESSIBILITY_RESET_COMMAND,
  typingBlocked,
} from "../accessibilityHealth";

// Lands on the exact control a Setup health row names, after its page shows.
function focusControl(selector: string) {
  window.setTimeout(() => {
    const el = document.querySelector<HTMLElement>(selector);
    if (!el) return;
    el.scrollIntoView?.({
      block: "center",
      behavior: window.matchMedia?.("(prefers-reduced-motion: reduce)").matches
        ? "auto"
        : "smooth",
    });
    const field = el.matches("button, select, input, textarea, a[href]")
      ? el
      : el.querySelector<HTMLElement>(
          "button:not(:disabled), select, input, textarea",
        );
    field?.focus({ preventScroll: true });
  }, 120);
}

export function SetupHealthPage({ app }: { app: AppState }) {
  const {
    permissions,
    speech,
    shell,
    settings,
    commandStatus,
    setShowSetup,
    requestSetupPermission,
    go,
    openCommandSetup,
  } = app;
  const fixHealth = (target: FixTarget) => {
    switch (target) {
      case "microphone":
        void requestSetupPermission("microphone");
        return;
      case "screen-recording":
        void requestSetupPermission("screen_recording");
        return;
      case "accessibility":
        void requestSetupPermission("accessibility");
        return;
      case "microphone-device":
        go("General");
        focusControl("#microphone");
        return;
      case "speech-model":
        go("Models");
        focusControl("#speech-models");
        return;
      case "dictation-shortcut":
        go("General");
        focusControl("#shortcut-dictation");
        return;
      case "prompt-shortcut":
        go("General");
        focusControl("#shortcut-prompt");
        return;
      case "command-shortcut":
        go("General");
        focusControl("#shortcut-command");
        return;
      case "text-model":
        go("Providers");
        return;
      case "command-access":
        openCommandSetup();
        return;
    }
  };
  const [relaunching, setRelaunching] = useState(false);
  const allow = () => {
    void requestSetupPermission("accessibility");
  };
  const rows = healthRows({
    permissions,
    speech,
    shell,
    preferences: settings?.preferences ?? null,
    command: commandStatus,
  });
  const summary = healthSummary(rows);
  const fix = (row: HealthRow) => {
    if (!row.fix) return;
    if (row.fix.target === "accessibility") allow();
    else fixHealth(row.fix.target);
  };
  return (
    <>
      <section className="section">
        <div className="group">
          <div className="health-summary">
            <span
              className={`health-ring ${summary.state === "blocked" ? "caution" : ""}`}
            >
              <Icon
                name={summary.state === "blocked" ? "alert" : "check"}
                size={22}
                stroke={2}
              />
            </span>
            <div>
              <h2>{summary.headline}</h2>
              <p className={summary.state === "partly" ? "caution-text" : ""}>
                {summary.detail}
              </p>
            </div>
            <button onClick={() => setShowSetup(true)}>Run setup again</button>
          </div>
        </div>
      </section>
      <HealthGroup
        id="checks-dictation"
        title="Dictation"
        rows={rows.filter((row) => row.group === "dictation")}
        onFix={fix}
        extra={(row) =>
          row.id === "accessibility" && typingBlocked(permissions) ? (
            <li className="row-detail" key="accessibility-help">
              {permissions?.paste_refused && (
                <p className="small">
                  Your last dictation was copied, not typed. Press ⌘V to paste
                  it.
                </p>
              )}
              <details>
                <summary>Still not working?</summary>
                <p className="small">
                  If Jargon is already switched on, macOS may be holding that
                  permission for an older copy of the app.
                </p>
                <ol className="small">
                  <li>
                    Open Accessibility settings, select Jargon and remove it
                    with the − button.
                  </li>
                  <li>
                    Come back, press Open settings again and switch Jargon on.
                  </li>
                </ol>
                <p className="small">
                  Still stuck? In Terminal run{" "}
                  <code>{ACCESSIBILITY_RESET_COMMAND}</code>. Then quit and
                  reopen Jargon and switch it on again.
                </p>
                <button
                  disabled={relaunching}
                  onClick={() => {
                    setRelaunching(true);
                    void invoke("setup_relaunch").catch(() =>
                      setRelaunching(false),
                    );
                  }}
                >
                  {relaunching ? "Relaunching…" : "Relaunch Jargon"}
                </button>
              </details>
            </li>
          ) : null
        }
      />
      <HealthGroup
        id="checks-modes"
        title="Prompt and Command"
        rows={rows.filter((row) => row.group === "modes")}
        onFix={fix}
        footnote="Command asks for Screen Recording only if you turn on screen access and choose screenshots."
      />
    </>
  );
}

function HealthGroup({
  id,
  title,
  rows,
  onFix,
  footnote,
  extra,
}: {
  id: string;
  title: string;
  rows: HealthRow[];
  onFix: (row: HealthRow) => void;
  footnote?: string;
  /** Extra list items shown right under a row (help for that row). */
  extra?: (row: HealthRow) => ReactNode;
}) {
  return (
    <section className="section" aria-labelledby={id}>
      <h2 className="section-label" id={id}>
        {title}
      </h2>
      <ul className="group" role="list" style={{ margin: 0, padding: 0 }}>
        {rows.map((row) => (
          <Fragment key={row.id}>
            <li className="row with-icon" data-status={row.status}>
              <span className="row-icon">
                <Icon name={row.icon} />
              </span>
              <span className="row-label">
                <span>{row.label}</span>
                <small>{row.detail}</small>
              </span>
              <span className="row-control">
                {row.fix && (
                  <button
                    onClick={() => onFix(row)}
                    aria-label={`${row.fix.label}: ${row.label}`}
                  >
                    {row.fix.label}
                  </button>
                )}
                <span
                  className={`check-icon ${
                    row.status === "ready"
                      ? ""
                      : row.status === "off"
                        ? "optional"
                        : "caution"
                  }`}
                  role="img"
                  aria-label={
                    row.status === "ready"
                      ? "Ready"
                      : row.status === "off"
                        ? "Not in use"
                        : "Needs attention"
                  }
                >
                  <Icon
                    name={
                      row.status === "ready"
                        ? "check"
                        : row.status === "off"
                          ? "plus"
                          : "alert"
                    }
                    size={12}
                    stroke={2.2}
                  />
                </span>
              </span>
            </li>
            {extra?.(row)}
          </Fragment>
        ))}
      </ul>
      {footnote && <p className="footnote">{footnote}</p>}
    </section>
  );
}
