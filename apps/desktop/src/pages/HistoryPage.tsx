import { Icon } from "../Icons";
import { HistoryPane } from "../HistoryPane";
import { historyCommand } from "../ipc";
import { dictate } from "../dictation-ipc";
import type { AppState } from "../useAppState";
export function HistoryPage({ app }: { app: AppState }) {
  const {
    historyHidden,
    setHistoryHidden,
    latestPrivacyEpoch,
    setError,
    privacyEpoch,
    settings,
    setSettings,
    accept,
    go,
  } = app;
  if (historyHidden)
    return (
      <section className="group history-off">
        <span className="row-icon history-off-icon">
          <Icon name="eye" size={22} />
        </span>
        <h2>History is hidden</h2>
        <p>Reopen when you’re ready to see saved text.</p>
        <button
          className="primary large"
          onClick={() => {
            const token = latestPrivacyEpoch.current;
            void historyCommand({ kind: "reopen" })
              .then(() => {
                if (token === latestPrivacyEpoch.current)
                  setHistoryHidden(false);
              })
              .catch((e: unknown) => setError(String(e)));
          }}
        >
          Reopen
        </button>
      </section>
    );
  return (
    <HistoryPane
      key={`history-${privacyEpoch}`}
      settings={settings}
      onSettings={setSettings}
      onRestore={async () => {
        accept(await dictate({ kind: "snapshot" }));
        go("General");
      }}
    />
  );
}
