import { Suspense, lazy, useState } from "react";
import { Icon } from "../Icons";
import { DiagnosticsPane } from "../DiagnosticsPane";
import { UpdateRecoveryPane } from "../UpdateRecoveryPane";
import { DryRunPane } from "../DryRunPane";
import { settingsCommand } from "../settingsIpc";
import type { AppState } from "../useAppState";
// Loaded on demand: few people open Practice.
const Practice = lazy(() => import("../Practice"));
export function AdvancedPage({ app }: { app: AppState }) {
  const {
    settings,
    setSettings,
    busy,
    setBusy,
    setError,
    active,
    privacyEpoch,
  } = app;
  const [practice, setPractice] = useState(false);
  const manageSettings = async (kind: "backup" | "restore" | "reset") => {
    setBusy(true);
    setError("");
    try {
      setSettings(await settingsCommand({ kind }));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };
  if (practice)
    return (
      <>
        <button className="quiet" onClick={() => setPractice(false)}>
          ← Back to Advanced
        </button>
        <Suspense fallback={null}>
          <Practice />
        </Suspense>
      </>
    );
  return (
    <>
      <section className="section" aria-labelledby="settings-data">
        <h2 className="section-label" id="settings-data">
          Settings
        </h2>
        <div className="group">
          <div className="row with-icon">
            <span className="row-icon">
              <Icon name="lock" />
            </span>
            <span className="row-label">
              <span>Backup</span>
              <small>
                {settings?.persistent
                  ? "Encrypted on this Mac. Key in Keychain."
                  : (settings?.error ?? "Opening encrypted settings…")}
              </small>
            </span>
            <span className="row-control">
              {!settings?.persistent && (
                <button
                  disabled={busy}
                  onClick={() => {
                    setBusy(true);
                    void settingsCommand({ kind: "reopen" })
                      .then(setSettings)
                      .catch((e) => setError(String(e)))
                      .finally(() => setBusy(false));
                  }}
                >
                  Reopen
                </button>
              )}
              <button
                disabled={busy || active}
                onClick={() => void manageSettings("restore")}
              >
                Restore…
              </button>
              <button
                disabled={busy || active || !settings?.persistent}
                onClick={() => void manageSettings("backup")}
              >
                Back up…
              </button>
            </span>
          </div>
          <div className="row with-icon">
            <span className="row-icon">
              <Icon name="refresh" />
            </span>
            <span className="row-label">
              <span>Reset preferences</span>
              <small>Return every preference to its default</small>
            </span>
            <button
              className="destructive"
              disabled={busy || active || !settings?.persistent}
              onClick={() => void manageSettings("reset")}
            >
              Reset…
            </button>
          </div>
        </div>
      </section>
      <section className="section" aria-labelledby="diagnostics-heading">
        <h2 className="section-label" id="diagnostics-heading">
          Diagnostics
        </h2>
        <DiagnosticsPane
          key={`diagnostics-${privacyEpoch}`}
          privacyEpoch={privacyEpoch}
        />
      </section>
      <UpdateRecoveryPane key={`update-${privacyEpoch}`} />
      <section className="section" aria-labelledby="tools-heading">
        <h2 className="section-label" id="tools-heading">
          Tools
        </h2>
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>Reload the window</span>
              <small>Use this if something looks stuck</small>
            </span>
            <button onClick={() => window.location.reload()}>Reload</button>
          </div>
          <div className="row">
            <span className="row-label">
              <span>Practice</span>
              <small>
                Try dictation on a made-up example. Nothing is recorded.
              </small>
            </span>
            <button disabled={active} onClick={() => setPractice(true)}>
              Open
            </button>
          </div>
        </div>
        <DryRunPane
          key={`dry-run-${privacyEpoch}`}
          busy={busy}
          privacyEpoch={privacyEpoch}
        />
      </section>
    </>
  );
}
