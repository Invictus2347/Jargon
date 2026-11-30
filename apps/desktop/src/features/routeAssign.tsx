import { useEffect, useState, useSyncExternalStore } from "react";
import {
  PROVIDER_LABELS,
  activeProvider,
  readyProviders,
  savedDefault,
  selectProvider,
  type ProviderId,
} from "../providers-default";
import { assignPlan, assignedNotice, type AssignPlan } from "../providerPanel";

/**
 * Connecting a cloud provider while nothing else was chosen makes it the model
 * for Prompt and Command, and says so. The notice outlives the pane that caused
 * it, so it lives in a tiny shared store the Providers page reads.
 */
interface Assigned {
  id: ProviderId;
  /** What Prompt and Command used before; null when there was no model. */
  previous: ProviderId | null;
}

let assigned: Assigned | null = null;
const listeners = new Set<() => void>();
const publish = (next: Assigned | null) => {
  assigned = next;
  listeners.forEach((listener) => listener());
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

/** Read before connecting: whether the new provider may take over. */
export async function planAssignment(): Promise<{
  plan: AssignPlan;
  previous: ProviderId | null;
}> {
  const active = await activeProvider();
  return { plan: assignPlan(active, savedDefault()), previous: active };
}

/** How long the notice stays, so a stale one never greets a later visit. */
const NOTICE_MS = 90_000;
let expiry: number | undefined;

/** Call after a connect that made `id` the rewriter under the "auto" plan. */
export function announceAssigned(id: ProviderId, previous: ProviderId | null) {
  window.clearTimeout(expiry);
  publish({ id, previous });
  expiry = window.setTimeout(() => publish(null), NOTICE_MS);
}

/**
 * The provider Prompt and Command use now, when connecting `routeId` would
 * replace a model the user already chose. Null when connecting is harmless.
 */
export function useReplaces(routeId: ProviderId | undefined): string | null {
  const [replaces, setReplaces] = useState<string | null>(null);
  useEffect(() => {
    if (!routeId) return;
    let off = false;
    const read = async () => {
      const active = await activeProvider();
      if (off) return;
      setReplaces(
        active &&
          active !== routeId &&
          assignPlan(active, savedDefault()) === "offer"
          ? PROVIDER_LABELS[active]
          : null,
      );
    };
    void read();
    const timer = window.setInterval(() => void read(), 1500);
    return () => {
      off = true;
      window.clearInterval(timer);
    };
  }, [routeId]);
  return replaces;
}

/** Inline confirmation before a connect that moves Prompt and Command. */
export function SwitchConfirm({
  from,
  to,
  busy,
  onConfirm,
  onCancel,
}: {
  from: string;
  to: string;
  busy?: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  return (
    <div className="row" role="group" aria-label="Confirm switching models">
      <span className="row-label">
        <span>Switch Prompt and Command to {to}?</span>
        <small role="status">
          They use {from} now. Saving this key stores it and makes {to} their
          model. You can switch back any time.
        </small>
      </span>
      <span className="row-control">
        <button
          type="button"
          className="quiet"
          disabled={busy}
          onClick={onCancel}
        >
          Cancel
        </button>
        <button
          type="button"
          className="primary"
          disabled={busy}
          onClick={onConfirm}
        >
          Connect and switch
        </button>
      </span>
    </div>
  );
}

/** One line after a provider took over Prompt and Command, with an undo. */
export function RouteNotice({ onChanged }: { onChanged?: () => void }) {
  const notice = useSyncExternalStore(
    subscribe,
    () => assigned,
    () => null,
  );
  const [active, setActive] = useState<ProviderId | null | undefined>();
  const [localReady, setLocalReady] = useState(false);
  const [error, setError] = useState("");
  const [working, setWorking] = useState(false);
  useEffect(() => {
    if (!notice) return;
    let off = false;
    const read = async () => {
      const [now, ready] = await Promise.all([
        activeProvider(),
        readyProviders().catch(() => null),
      ]);
      if (off) return;
      setActive(now);
      setLocalReady(!!ready?.local);
    };
    void read();
    const timer = window.setInterval(() => void read(), 1500);
    return () => {
      off = true;
      window.clearInterval(timer);
    };
  }, [notice]);
  // The user moved on (chose another model, or disconnected): nothing to undo.
  useEffect(() => {
    if (notice && active !== undefined && active !== notice.id) publish(null);
  }, [notice, active]);
  if (!notice || active !== notice.id) return null;
  const canUndo = notice.previous === "local" && localReady;
  const undo = async () => {
    setWorking(true);
    setError("");
    try {
      await selectProvider("local");
      publish(null);
      onChanged?.();
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setWorking(false);
    }
  };
  return (
    <div className="route-notice" role="status">
      <span>{assignedNotice(PROVIDER_LABELS[notice.id])}</span>
      {canUndo && (
        <button
          type="button"
          className="quiet"
          disabled={working}
          onClick={() => void undo()}
        >
          Undo
        </button>
      )}
      <button
        type="button"
        className="quiet icon-only"
        aria-label="Dismiss notice"
        onClick={() => publish(null)}
      >
        <span aria-hidden="true">×</span>
      </button>
      {error && (
        <span role="alert" className="composition-error">
          {error}
        </span>
      )}
    </div>
  );
}
