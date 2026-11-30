import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { LocalServerPicker } from "./LocalServerPicker";
import type { LocalEndpointSnapshot } from "./compositionTypes";
import {
  compositionCommand,
  connectLocal,
  discoverLocal,
  startLocalRuntime,
  testLocalConnection,
} from "./compositionIpc";
import { saveDefault } from "./providers-default";

/** Reply reserve for Ollama and LM Studio: their 4096-token default leaves room for about 2.5 KB of text. */
const REPLY_TOKENS = 768;

export function LocalServerPane({ busy }: { busy: boolean }) {
  const [snapshot, setSnapshot] = useState<LocalEndpointSnapshot | null>(null);
  const refresh = useCallback(
    () =>
      compositionCommand<LocalEndpointSnapshot>({ kind: "connection" })
        .then(setSnapshot)
        .catch(() => {}),
    [],
  );
  useEffect(() => {
    let disposed = false;
    let release: (() => void) | undefined;
    void listen<LocalEndpointSnapshot>("local-connection-v1", (e) => {
      if (!disposed) setSnapshot(e.payload);
    }).then((stop) => {
      if (disposed) stop();
      else release = stop;
    });
    void refresh();
    return () => {
      disposed = true;
      release?.();
    };
  }, [refresh]);
  return (
    <LocalServerPicker
      snapshot={snapshot}
      busy={busy}
      discover={async (origin) => (await discoverLocal(origin)).servers}
      start={startLocalRuntime}
      test={testLocalConnection}
      onUse={async (server, model) => {
        setSnapshot(
          await connectLocal({
            origin: server.origin,
            model,
            outputTokens: REPLY_TOKENS,
            consent: true,
            protocol: "openai",
          }),
        );
        // Connecting makes it the rewriter; remember that across launches.
        saveDefault("local");
      }}
      onDisconnect={async () => {
        setSnapshot(await compositionCommand({ kind: "disconnect" }));
      }}
    />
  );
}
