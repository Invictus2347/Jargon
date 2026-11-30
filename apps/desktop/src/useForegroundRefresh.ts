import { useEffect, useRef, useState } from "react";

/** Read-only native snapshots: one request at a time and one coalesced follow-up. */
export function useForegroundRefresh<T>(
  request: () => Promise<T>,
  identity: string,
  enabled = true,
) {
  const [value, setValue] = useState<T | null>(null);
  const [error, setError] = useState("");
  const [pending, setPending] = useState(false);
  const binding = useRef({ identity, enabled, request });
  binding.current = { identity, enabled, request };
  const stateBinding = useRef({ identity, request });
  const flight = useRef(false);
  const queued = useRef(false);
  const refresh = useRef<() => void>(() => {});

  useEffect(() => {
    let disposed = false;
    stateBinding.current = { identity, request };
    setValue(null);
    setError("");
    setPending(false);
    const current = () =>
      !disposed &&
      binding.current.identity === identity &&
      binding.current.request === request;
    const run = () => {
      if (!current() || !binding.current.enabled) return;
      if (flight.current) {
        queued.current = true;
        return;
      }
      flight.current = true;
      queued.current = false;
      setPending(true);
      setError("");
      void Promise.resolve()
        .then(() =>
          current() && binding.current.enabled ? request() : undefined,
        )
        .then(
          (next) => {
            if (next !== undefined && current() && !queued.current)
              setValue(next);
          },
          (failure: unknown) => {
            if (current() && !queued.current) setError(String(failure));
          },
        )
        .finally(() => {
          flight.current = false;
          if (current()) setPending(false);
          if (queued.current) {
            queued.current = false;
            refresh.current();
          }
        });
    };
    refresh.current = run;
    const foreground = () => {
      if (document.visibilityState === "visible") run();
    };
    window.addEventListener("focus", foreground);
    document.addEventListener("visibilitychange", foreground);
    return () => {
      disposed = true;
      window.removeEventListener("focus", foreground);
      document.removeEventListener("visibilitychange", foreground);
      refresh.current = () => {};
    };
  }, [identity, request]);

  useEffect(() => {
    if (enabled) refresh.current();
  }, [identity, request, enabled]);

  const sameBinding =
    stateBinding.current.identity === identity &&
    stateBinding.current.request === request;
  return {
    value: sameBinding ? value : null,
    error: sameBinding ? error : "",
    pending: sameBinding && pending,
    refresh: () => refresh.current(),
  };
}
