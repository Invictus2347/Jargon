import { setVisibleInterval } from "./visibleInterval";
import { useEffect, useState, type ReactNode } from "react";
import { call } from "./ipc";
import { listen } from "@tauri-apps/api/event";
import { BundledModelSettings } from "./BundledModelSettings";
import type {
  BundledModelProfile,
  BundledModelSnapshot,
  BundledInstallProgress,
} from "./BundledModelSettings";
type Command =
  | { kind: "status" | "load" | "unload" | "cancel" }
  | { kind: "download" | "import" | "select" | "remove"; id: string };
interface State {
  catalog: BundledModelProfile[];
  snapshot: BundledModelSnapshot;
  route: "bundled" | "local_endpoint" | "direct_api" | "openrouter";
  available: boolean;
}
function command(command: Command): Promise<State> {
  return call<Command, State>("bundled_ipc", command);
}
export function useRewriteAvailability() {
  const [state, setState] = useState<State | null>(null);
  useEffect(() => {
    let disposed = false;
    const refresh = () =>
      void command({ kind: "status" })
        .then((value) => {
          if (!disposed) setState(value);
        })
        .catch(() => {
          if (!disposed) setState(null);
        });
    const stop = listen<State>("bundled-status-v1", ({ payload }) => {
      if (!disposed) setState(payload);
    });
    refresh();
    const timer = setVisibleInterval(refresh, 1500);
    return () => {
      disposed = true;
      timer();
      void stop.then((unlisten) => unlisten());
    };
  }, []);
  return state;
}
export function BundledPane({
  busy,
  details,
  privacyNote,
}: {
  busy: boolean;
  details?: ReactNode;
  privacyNote?: boolean;
}) {
  const state = useRewriteAvailability();
  const [progress, setProgress] = useState<BundledInstallProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let disposed = false;
    const stop = listen<BundledInstallProgress>(
      "bundled-progress-v1",
      ({ payload }) => {
        if (!disposed) setProgress(payload);
      },
    );
    return () => {
      disposed = true;
      void stop.then((unlisten) => unlisten());
    };
  }, []);
  const act = async (value: Command) => {
    setError(null);
    try {
      await command(value);
      return true;
    } catch (e) {
      setError(String(e));
      return false;
    } finally {
      setProgress(null);
    }
  };
  /** Starts `value` and resolves at once; errors show through `act`. */
  const fire = (value: Command) => {
    void act(value);
    return Promise.resolve();
  };
  return (
    <BundledModelSettings
      catalog={state?.catalog ?? []}
      snapshot={state?.snapshot ?? null}
      progress={progress}
      error={error}
      busy={busy}
      details={details}
      privacyNote={privacyNote}
      routeActive={state?.route === "bundled"}
      // One click: download, verify, make it the rewriter and warm it.
      onInstall={async (id) => {
        if (
          (await act({ kind: "download", id })) &&
          (await act({ kind: "select", id }))
        )
          await act({ kind: "load" });
      }}
      onImport={(id) => fire({ kind: "import", id })}
      // Use means ready: free any other loaded model, choose this one and warm
      // it, so there is no separate load step.
      onSelect={async (id) => {
        const loaded = state?.snapshot?.loadedModelId;
        if (loaded && loaded !== id && !(await act({ kind: "unload" }))) return;
        if (await act({ kind: "select", id })) await act({ kind: "load" });
      }}
      onRemove={(id) => fire({ kind: "remove", id })}
      onLoad={() => fire({ kind: "load" })}
      onUnload={() => fire({ kind: "unload" })}
      onCancel={() => fire({ kind: "cancel" })}
    />
  );
}
