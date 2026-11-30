import { Fragment, Suspense, lazy } from "react";
import { Icon } from "./Icons";
import { commandFix } from "./commandFix";
import { generalHeadline } from "./readiness";
import { ErrorBoundary } from "./ErrorBoundary";
import { friendlyModelName } from "./modelLabel";
import { shortcutParts, spokenShortcut } from "./shortcut";
import { PostprocessingSettings } from "./CompositionPane";
import { useAppState } from "./useAppState";
import { navGroups, navIcons, pageTitle } from "./pages/navigation";
import { GeneralPage } from "./pages/GeneralPage";
import { SetupHealthPage } from "./pages/SetupHealthPage";
import { ModelsPage } from "./pages/ModelsPage";
import { JargonPage } from "./pages/JargonPage";
import { CodePhrasesPage } from "./pages/CodePhrasesPage";
import { HistoryPage } from "./pages/HistoryPage";
import { AdvancedPage } from "./pages/AdvancedPage";
import { AboutPage } from "./pages/AboutPage";
// First run is only reached by a new user or an explicit action; loading it on
// demand keeps ~100 kB of script and 50 kB of CSS off every normal launch.
const FirstRun = lazy(() =>
  import("./FirstRunFlow").then((m) => ({ default: m.FirstRun })),
);
export default function App() {
  const app = useAppState();
  const {
    page,
    go,
    heading,
    scrolled,
    setScrolled,
    showSetup,
    setShowSetup,
    setScreenContextOpen,
    setHighlightVision,
    permissions,
    requestSetupPermission,
    shell,
    settings,
    savePreferences,
    privacyEpoch,
    snapshot,
    act,
    startRecording,
    speech,
    progress,
    model,
    modelBusy,
    pendingModel,
    selected,
    input,
    busy,
    error,
    setError,
    editing,
    active,
    readyState,
    blocked,
    needsAttention,
    commandStatus,
  } = app;
  const ready = snapshot?.phase === "ready";
  const recording = snapshot?.phase === "recording";
  const fix = error ? null : commandFix(snapshot?.error?.code);
  if (showSetup)
    return (
      <Suspense fallback={null}>
        <FirstRun
          permissions={permissions}
          speech={speech}
          shell={shell}
          extraShortcuts={{
            prompt: settings?.preferences.prompt_shortcut ?? null,
            command: settings?.preferences.contextual_shortcut ?? null,
          }}
          behavior={settings?.preferences.shortcut_behavior ?? null}
          preferences={settings?.preferences ?? null}
          onSavePreferences={(patch) => savePreferences(patch)}
          commandReady={commandStatus.ready}
          snapshot={snapshot}
          progress={progress}
          modelBusy={pendingModel}
          busy={busy}
          error={error || snapshot?.error?.message || ""}
          onRequest={requestSetupPermission}
          onModel={model}
          onStart={() =>
            void act({
              kind: "start",
              device_id: input || null,
              literal: false,
            })
          }
          onStop={() =>
            snapshot?.session &&
            void act({ kind: "stop", session: snapshot.session })
          }
          onDismiss={() => void act({ kind: "dismiss" })}
          onShortcut={(next) => savePreferences({ dictation_shortcut: next })}
          onLeave={(next) => {
            setShowSetup(false);
            if (next) go(next);
          }}
          onFinish={(openCommand) => {
            try {
              localStorage.setItem("jargon.first-run.v1", "complete");
            } catch {
              /* This preference is optional. */
            }
            setShowSetup(false);
            if (openCommand) setScreenContextOpen((n) => n + 1);
            go("General");
          }}
        />
      </Suspense>
    );
  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="titlebar-inset" data-tauri-drag-region />
        <div className="brand" data-tauri-drag-region>
          <img src="/brand/monogram.svg" alt="" width="30" height="30" />
          <strong>jargon</strong>
        </div>
        <nav aria-label="Settings">
          {navGroups.map((group, index) => (
            <Fragment key={group.join()}>
              {index > 0 && <div className="nav-divider" role="separator" />}
              {group.map((p) => (
                <button
                  key={p}
                  className={`nav-item ${page === p ? "selected" : ""}`}
                  data-page={p.toLowerCase().replace(/\s+/g, "-")}
                  aria-current={page === p ? "page" : undefined}
                  onClick={() => go(p)}
                >
                  <span className="nav-symbol">
                    <Icon name={navIcons[p]} />
                  </span>
                  {pageTitle(p)}
                  {p === "Setup health" && needsAttention && (
                    <span className="nav-badge" aria-label="Needs attention" />
                  )}
                </button>
              ))}
            </Fragment>
          ))}
        </nav>
        <div className="sidebar-bottom">
          <button
            className={`nav-item ${page === "About" ? "selected" : ""}`}
            aria-current={page === "About" ? "page" : undefined}
            onClick={() => go("About")}
          >
            <span className="nav-symbol">
              <Icon name="about" />
            </span>
            About
          </button>
        </div>
      </aside>
      <div className="main-column">
        <header
          className={`toolbar ${scrolled ? "scrolled" : ""}`}
          data-tauri-drag-region
        >
          <span className="toolbar-title" aria-hidden="true">
            {pageTitle(page)}
          </span>
          <span className="toolbar-spacer" />
          <button
            className="quick-record"
            disabled={
              !snapshot || busy || pendingModel || !selected || ready || editing
            }
            onClick={() => {
              if (recording && snapshot?.session) {
                void act({ kind: "stop", session: snapshot.session });
                return;
              }
              if (active) return;
              go("General");
              startRecording();
            }}
            title={
              selected ? "Start a dictation" : "Choose a speech model first"
            }
          >
            <Icon name="mic" size={13} />
            {recording ? "Stop" : "Try dictation"}
            {shell?.shortcut && (
              <>
                <kbd aria-hidden="true">
                  {/* One chord, one group: thin spaces keep ⌃⇧ and the key together. */}
                  {shortcutParts(shell.shortcut, "mac").join("\u2009")}
                </kbd>
                <span className="sr-only">
                  , shortcut {spokenShortcut(shell.shortcut)}
                </span>
              </>
            )}
          </button>
          {blocked && (
            <button
              className="model-chip missing"
              onClick={() => go("Setup health")}
              title="Jargon needs Accessibility to type into apps"
            >
              <span className="dot" />
              Can’t type yet
            </button>
          )}
          <button
            className={`model-chip ${
              modelBusy || speech?.status.operation
                ? "busy"
                : selected
                  ? ""
                  : "missing"
            }`}
            onClick={() => go("Models")}
            title={selected ? `Speech model: ${selected.name}` : "Speech model"}
          >
            <span className="dot" />
            {selected ? friendlyModelName(selected.name) : "Choose a model"}
            <Icon name="chevron" size={11} stroke={2} />
          </button>
        </header>
        <ErrorBoundary key={page} scope="page">
          <main
            className="scroll"
            onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 36)}
          >
            <div className="intro" hidden={page === "About"}>
              {/* System Settings convention: a page shows its name and goes
                  straight to the controls. General alone shows a headline,
                  from live readiness. */}
              <h1 ref={heading} tabIndex={-1}>
                {page === "General"
                  ? generalHeadline(
                      readyState,
                      snapshot?.phase,
                      !!(error || snapshot?.error),
                    )
                  : pageTitle(page)}
              </h1>
              {page === "General" &&
                (readyState.state === "blocked" ||
                  readyState.state === "partly") &&
                !error &&
                !snapshot?.error && (
                  <div role="status" className="readiness">
                    <p>{readyState.detail}</p>
                    {readyState.fixPage && readyState.fixPage !== page && (
                      <button onClick={() => go(readyState.fixPage!)}>
                        {readyState.fixLabel}
                      </button>
                    )}
                  </div>
                )}
            </div>
            {(error || snapshot?.error) && (
              <div role="alert" className="error alert-banner">
                <strong>{error || snapshot?.error?.message}</strong>
                <div className="alert-actions">
                  {snapshot?.retry_available && (
                    <button
                      disabled={busy}
                      onClick={() =>
                        snapshot.session &&
                        void act({ kind: "retry", session: snapshot.session })
                      }
                    >
                      Try again
                    </button>
                  )}
                  {fix && (
                    <button
                      disabled={busy}
                      onClick={() => {
                        if (fix.action === "providers") go("Providers");
                        else if (fix.action === "vision_models") {
                          setHighlightVision((n) => n + 1);
                          go("Models");
                        } else if (fix.action === "screen_settings") {
                          setScreenContextOpen((n) => n + 1);
                          go("General");
                        } else void requestSetupPermission(fix.action);
                      }}
                    >
                      {fix.label}
                    </button>
                  )}
                  <button
                    onClick={() => {
                      setError("");
                      void act({ kind: "dismiss" });
                    }}
                  >
                    Dismiss
                  </button>
                </div>
              </div>
            )}
            {page === "General" && <GeneralPage app={app} />}
            {page === "Setup health" && <SetupHealthPage app={app} />}
            {page === "Models" && <ModelsPage app={app} />}
            {page === "Providers" && (
              <PostprocessingSettings
                privacyEpoch={privacyEpoch}
                key={`providers-${privacyEpoch}`}
                busy={active || busy}
                preferences={settings?.preferences ?? null}
                onSave={savePreferences}
              />
            )}
            {page === "Jargon" && <JargonPage app={app} />}
            {page === "Code phrases" && <CodePhrasesPage app={app} />}
            {page === "History" && <HistoryPage app={app} />}
            {page === "Advanced" && <AdvancedPage app={app} />}
            {page === "About" && <AboutPage />}
          </main>
        </ErrorBoundary>
      </div>
    </div>
  );
}
