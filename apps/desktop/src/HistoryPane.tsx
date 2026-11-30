import { listen } from "@tauri-apps/api/event";
import { supersede } from "./supersede";
import { useCallback, useEffect, useRef, useState } from "react";
import HistoryBrowser from "./HistoryBrowser";
import { historyCommand } from "./ipc";
import { settingsCommand } from "./settingsIpc";
import type { SettingsSnapshot } from "./settingsIpc";
import type {
  DictationSnapshot,
  HistoryCommand,
  HistoryPage as Page,
  HistoryRecord,
  HistoryReply,
  HistoryRetention,
  HistoryStatus,
} from "./generated/contracts";

const empty: Page = {
  status: {
    enabled: false,
    retention: "seven_days",
    effective_max_age_ms: 604800000,
    generation: 0,
    count: 0,
    clock_rollback: false,
  },
  entries: [],
  next_offset: null,
};
function receipt(reply: HistoryReply): string {
  switch (reply.kind) {
    case "saved":
      return "Saved to encrypted history.";
    case "changed":
      return "History updated.";
    case "exported":
      return `Exported ${reply.count} selected entries.`;
    case "cancelled":
      return "Export cancelled.";
    case "committed":
      return `History ${reply.effect} completed before the view changed. Refresh to see its current state.`;
    default:
      return "";
  }
}

export function HistoryPane({
  settings,
  onSettings,
  onRestore,
}: {
  settings: SettingsSnapshot | null;
  onSettings: (value: SettingsSnapshot) => void;
  onRestore: () => Promise<void>;
}) {
  const [page, setPage] = useState<Page>(empty);
  const [selected, setSelected] = useState<HistoryRecord | null>(null);
  const [available, setAvailable] = useState(false);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const epoch = useRef(0);
  const pending = useRef(false);
  const refresh = useCallback(async (token: number) => {
    const reply = await historyCommand({ kind: "list", offset: 0, limit: 25 });
    if (token !== epoch.current || reply.kind !== "page") return;
    setPage(reply.page);
    setSelected(null);
    setAvailable(true);
  }, []);
  useEffect(() => {
    const token = ++epoch.current;
    pending.current = true;
    setBusy(true);
    setSelected(null);
    setPage(empty);
    setAvailable(false);
    void refresh(token)
      .catch((e: unknown) => {
        if (token === epoch.current) setError(String(e));
      })
      .finally(() => {
        if (token === epoch.current) {
          pending.current = false;
          setBusy(false);
        }
      });
    return () => {
      supersede(epoch);
      void historyCommand({ kind: "dismiss" }).catch(() => {});
    };
  }, [refresh, settings?.revision]);
  const run = async (operation: (token: number) => Promise<void>) => {
    if (pending.current) return;
    pending.current = true;
    const token = epoch.current;
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await operation(token);
    } catch (e) {
      if (token === epoch.current) {
        setSelected(null);
        setError(String(e));
        // Retention or another view may have invalidated the old generation.
        await refresh(token).catch(() => {
          setAvailable(false);
          setPage(empty);
        });
      }
    } finally {
      if (token === epoch.current) {
        pending.current = false;
        setBusy(false);
      }
    }
  };
  const action = (command: HistoryCommand) =>
    void run(async (token) => {
      const reply = await historyCommand(command);
      if (token !== epoch.current) return;
      if (reply.kind === "record") {
        if (reply.generation === page.status.generation)
          setSelected(reply.record);
        else await refresh(token);
      } else if (reply.kind === "restored") {
        setSelected(null);
        await onRestore();
      } else {
        setNotice(receipt(reply));
        await refresh(token);
      }
    });
  const policy = (enabled: boolean, retention: HistoryRetention) =>
    void run(async (token) => {
      if (!settings?.persistent || settings.error)
        throw new Error("Reopen encrypted settings before changing history.");
      const result = await settingsCommand({
        kind: "save",
        expected_revision: settings.revision,
        preferences: {
          ...settings.preferences,
          history_enabled: enabled,
          history_days:
            retention === "one_day" ? 1 : retention === "seven_days" ? 7 : 30,
        },
      });
      if (token !== epoch.current) return;
      onSettings(result);
      await refresh(token);
    });
  // Latest page for the long-lived listeners below, so they subscribe once
  // instead of re-subscribing (two IPC round trips each, with a window where an
  // event could be missed) every time the page changes.
  const current = useRef(page);
  current.current = page;
  const clearExpired = useCallback(() => {
    const token = ++epoch.current;
    setSelected(null);
    setPage(empty);
    setAvailable(false);
    pending.current = true;
    setBusy(true);
    void refresh(token)
      .catch((e: unknown) => {
        if (token === epoch.current) setError(String(e));
      })
      .finally(() => {
        if (token === epoch.current) {
          pending.current = false;
          setBusy(false);
        }
      });
  }, [refresh]);
  useEffect(() => {
    let disposed = false;
    const stop = listen<HistoryStatus>("history-status-v1", ({ payload }) => {
      if (disposed) return;
      const known = current.current.status;
      if (
        payload.generation !== known.generation ||
        payload.enabled !== known.enabled ||
        payload.clock_rollback !== known.clock_rollback
      )
        clearExpired();
    });
    const failure = listen<string>("history-error-v1", () => {
      if (disposed) return;
      ++epoch.current;
      setSelected(null);
      setPage(empty);
      setAvailable(false);
      pending.current = false;
      setBusy(false);
      setError("History maintenance needs attention. Refresh to retry.");
    });
    return () => {
      disposed = true;
      void stop.then((unlisten) => unlisten());
      void failure.then((unlisten) => unlisten());
    };
  }, [clearExpired]);
  useEffect(() => {
    const expires = page.entries.reduce(
      (min, entry) => Math.min(min, entry.summary.expires_at_ms),
      Infinity,
    );
    if (!Number.isFinite(expires)) return;
    const timer = window.setTimeout(
      clearExpired,
      Math.min(2147483647, Math.max(0, expires - Date.now())),
    );
    return () => window.clearTimeout(timer);
  }, [page, clearExpired]);
  const generation = { expected_generation: page.status.generation };
  return (
    <>
      <HistoryBrowser
        viewKey={`${epoch.current}:${page.status.generation}`}
        status={page.status}
        entries={page.entries.map((entry) => ({
          ...entry.summary,
          snippet: entry.snippet,
        }))}
        selected={selected}
        available={available}
        busy={busy}
        hasMore={page.next_offset !== null}
        policyAllowsHistory={!!settings?.persistent && !settings.error}
        errorMessage={error}
        statusMessage={notice}
        onRefresh={() => void run(refresh)}
        onEnable={() => policy(true, "seven_days")}
        onDisableAndDelete={() => policy(false, page.status.retention)}
        onRetentionChange={(retention) => policy(true, retention)}
        onInspect={(id) => action({ kind: "read", id, ...generation })}
        onDelete={(id) => action({ kind: "delete", id, ...generation })}
        onDeleteAll={() => action({ kind: "delete_all", ...generation })}
        onExportSelected={(ids) =>
          action({ kind: "export_selected", ids, ...generation })
        }
        onRestoreToReview={(id) =>
          action({ kind: "restore_to_review", id, ...generation })
        }
        onCopy={async (id) => {
          try {
            const reply = await historyCommand({
              kind: "read",
              id,
              ...generation,
            });
            if (
              reply.kind !== "record" ||
              reply.generation !== page.status.generation
            )
              return false;
            await navigator.clipboard.writeText(reply.record.text);
            return true;
          } catch {
            setError("Couldn’t copy that text.");
            return false;
          }
        }}
        onLoadMore={() =>
          void run(async (token) => {
            if (page.next_offset === null) return;
            const reply = await historyCommand({
              kind: "list",
              offset: page.next_offset,
              limit: 25,
            });
            if (token !== epoch.current || reply.kind !== "page") return;
            if (reply.page.status.generation !== page.status.generation) {
              await refresh(token);
              return;
            }
            setPage({
              ...reply.page,
              entries: [...page.entries, ...reply.page.entries],
            });
          })
        }
      />
    </>
  );
}

/** Explicit save binds the native completed revision; no renderer text is sent. */
export function SaveHistory({
  snapshot,
  disabled,
}: {
  snapshot: DictationSnapshot;
  disabled: boolean;
}) {
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const save = async (selection: "original" | "draft") => {
    if (!snapshot.session || busy) return;
    setBusy(true);
    setMessage("");
    try {
      const page = await historyCommand({ kind: "list", offset: 0, limit: 1 });
      if (!alive.current || page.kind !== "page") return;
      const result = await historyCommand({
        kind: "save_selected",
        session: snapshot.session,
        selection,
        expected_generation: page.page.status.generation,
      });
      if (alive.current) setMessage(receipt(result));
    } catch (e) {
      if (alive.current) setMessage(String(e));
    } finally {
      if (alive.current) setBusy(false);
    }
  };
  return (
    <div className="actions section">
      <button
        disabled={disabled || busy || !snapshot.draft}
        onClick={() => void save("draft")}
      >
        Save to history
      </button>
      {snapshot.source !== "selected_code_phrase" && (
        <button
          disabled={disabled || busy || !snapshot.original}
          onClick={() => void save("original")}
        >
          Save original
        </button>
      )}
      {message && <p role="status">{message}</p>}
    </div>
  );
}
