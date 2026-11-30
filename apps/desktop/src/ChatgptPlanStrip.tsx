import { useEffect, useState } from "react";
import {
  INDICATOR_TEXT,
  MANAGE_USAGE_LABEL,
  MANAGE_USAGE_URL,
  usageLimitNotice,
} from "./chatgptPlanUi";
import { activeProvider, type ProviderId } from "./providers-default";

/** "Using ChatGPT plan" with a link to where the plan's usage is managed. */
export function PlanIndicator() {
  return (
    <>
      {INDICATOR_TEXT} ·{" "}
      <a href={MANAGE_USAGE_URL} target="_blank" rel="noreferrer">
        {MANAGE_USAGE_LABEL}
      </a>
    </>
  );
}

/**
 * The send and review surface's ChatGPT plan state: the indicator while the
 * ChatGPT route is the one in use, and on a usage-limit failure the notice with
 * "Manage usage" as its primary action. Renders nothing on any other route.
 */
export function ChatgptPlanStrip({
  remoteErrorCode,
  refreshKey,
}: {
  remoteErrorCode?: string;
  /** Changes whenever the session or its result changes. */
  refreshKey: string | number;
}) {
  const [route, setRoute] = useState<ProviderId | null>(null);
  useEffect(() => {
    let live = true;
    void activeProvider().then((id) => {
      if (live) setRoute(id);
    });
    return () => {
      live = false;
    };
  }, [refreshKey, remoteErrorCode]);
  if (route !== "chatgpt") return null;
  const limit = usageLimitNotice(route, remoteErrorCode);
  return (
    <>
      <p className="footnote plan-strip">
        <PlanIndicator />
      </p>
      {limit && (
        <div role="alert" className="plan-limit">
          <strong>{limit.title}</strong>
          <span>{limit.body}</span>
          <a
            className="plan-limit-action"
            href={limit.url}
            target="_blank"
            rel="noreferrer"
          >
            {limit.actionLabel}
          </a>
        </div>
      )}
    </>
  );
}
