import { Icon } from "../Icons";
import { CompositionPane } from "../CompositionPane";
import { CodePhraseReview } from "../CodePhraseReview";
import { SaveHistory } from "../HistoryPane";
import { ScreenContextSettings } from "../ScreenContextSettings";
import { choosePhrase } from "../ipc";
import type { AppState } from "../useAppState";
import { DictationCard } from "./general/DictationCard";
import { DraftSection } from "./general/DraftSection";
import { InsertionSection } from "./general/InsertionSection";
import { SessionTools } from "./general/SessionTools";
import { ShortcutsSection } from "./general/ShortcutsSection";
import { InputSection } from "./general/InputSection";
export function GeneralPage({ app }: { app: AppState }) {
  const {
    selected,
    go,
    snapshot,
    editing,
    setEditing,
    effectivePreferences,
    busy,
    active,
    profileReply,
    phrase,
    accept,
    setBusy,
    setError,
    contextualSession,
    shell,
    settings,
    privacyEpoch,
    notice,
    permissions,
    requestSetupPermission,
    savePreferences,
    screenContextOpen,
  } = app;
  const ready = snapshot?.phase === "ready";
  return (
    <>
      {!selected && (
        <div className="group section">
          <div className="row with-icon">
            <span className="row-icon">
              <Icon name="models" />
            </span>
            <div className="row-label">
              <span>Download a speech model</span>
              <small>Runs on this Mac. No account needed.</small>
            </div>
            <div className="row-control">
              <button className="primary" onClick={() => go("Models")}>
                Choose model
              </button>
            </div>
          </div>
        </div>
      )}
      <DictationCard app={app} />
      <DraftSection app={app} />
      <InsertionSection app={app} />
      {ready && !editing && (
        <CompositionPane
          key={`${snapshot.session?.session_id}:${snapshot.session?.generation}:${snapshot.session?.revision_id}`}
          snapshot={snapshot}
          preferences={effectivePreferences}
          busy={busy}
          editing={editing}
          resolvedProfile={profileReply?.resolved ?? null}
          exactPhrase={!!phrase?.expanded}
          onSnapshot={accept}
          onEdit={() => setEditing(true)}
        />
      )}
      {phrase && !editing && (
        <CodePhraseReview
          result={phrase}
          busy={busy || active}
          onChoose={(version) => {
            if (!snapshot?.session) return;
            setBusy(true);
            setError("");
            void choosePhrase(snapshot.session, version)
              .then((response) => {
                accept(response.snapshot);
              })
              .catch((error) => setError(String(error)))
              .finally(() => setBusy(false));
          }}
        />
      )}
      {contextualSession && shell?.contextual_label && (
        <p className="small" role="status">
          {shell.contextual_label}
        </p>
      )}
      <SessionTools app={app} />
      {ready && settings?.preferences.history_enabled && (
        <SaveHistory
          key={`save-${privacyEpoch}:${snapshot.session?.session_id}:${snapshot.session?.generation}:${snapshot.session?.revision_id}`}
          snapshot={snapshot}
          disabled={busy || editing}
        />
      )}
      {!!(
        snapshot?.mapping_summary?.applied_count ||
        snapshot?.mapping_summary?.notice
      ) && (
        <p className="small" role="status">
          {snapshot.mapping_summary.applied_count} exact phrases swapped in.{" "}
          {snapshot.mapping_summary.notice ?? "Original remains unchanged."}
        </p>
      )}
      <p className="small" role="status">
        {notice}
      </p>
      <ShortcutsSection app={app} />
      <ScreenContextSettings
        preferences={settings?.preferences ?? null}
        permissions={permissions}
        disabled={busy || active || !settings?.persistent}
        onSave={(patch) => void savePreferences(patch)}
        onRequest={(kind) => void requestSetupPermission(kind)}
        onProviders={() => go("Providers")}
        openRequest={screenContextOpen}
      />
      <InputSection app={app} />
      <section className="section" aria-labelledby="system-heading">
        <h2 className="section-label" id="system-heading">
          System
        </h2>
        <div className="group">
          <label className="row">
            <span className="row-label">
              <span>Open at login</span>
              {shell?.login_status === "requires_approval" && (
                <small>
                  Approve Jargon in System Settings › General › Login Items
                </small>
              )}
            </span>
            <input
              type="checkbox"
              checked={settings?.preferences.open_at_login ?? false}
              disabled={busy || active || !settings?.persistent}
              onChange={(e) =>
                void savePreferences({
                  open_at_login: e.target.checked,
                })
              }
            />
          </label>
        </div>
      </section>
    </>
  );
}
