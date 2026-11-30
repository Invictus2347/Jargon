import { useEffect, useRef, useState, type ReactNode } from "react";
import type {
  DictationKey,
  SelectionContextView,
  WindowContextView,
} from "./generated/contracts";
import type { ContextKind } from "./context-ipc";
import { Icon, type IconName } from "./Icons";
import "./ContextSource.css";

/** Everything the two context sources say differently. */
interface SourceCopy {
  className: string;
  region: string;
  title: string;
  icon: IconName;
  label: string;
  reading: string;
  include: string;
  refresh: string;
  unavailable: string;
  readingOnly: string;
  truncated: string;
  included: string;
  method: string;
  bounds: string;
  expired: string;
}
const copy: Record<ContextKind, SourceCopy> = {
  selection: {
    className: "selection-context",
    region: "Selected text context",
    title:
      "Selected text is evidence for your draft. It does not approve replacing the source.",
    icon: "phrases",
    label: "Selected text",
    reading: "Reading selection…",
    include: "Include selected text…",
    refresh: "Refresh selection…",
    unavailable:
      "Selection capture is unavailable. You can add context to your draft manually.",
    readingOnly: "Reading only the selected text from the approved source…",
    truncated:
      "Only a bounded beginning of the selection is included. Review it before composing.",
    included: "Included selected text",
    method: "Selected text through Accessibility",
    bounds: "Selection bounds",
    expired:
      "This selection is too old to send. Refresh it or omit it in a new revision.",
  },
  window: {
    className: "window-context",
    region: "Focused visible text context",
    title:
      "Focused visible text is evidence for your draft. It does not approve replacing the source.",
    icon: "book",
    label: "Window text",
    reading: "Reading window…",
    include: "Include focused visible text…",
    refresh: "Refresh window…",
    unavailable:
      "Window capture is unavailable. You can add context to your draft manually.",
    readingOnly:
      "Reading only the focused visible text from the approved source…",
    truncated:
      "Only part of the focused visible text is included. Review the omissions before composing.",
    included: "Included focused visible text",
    method: "Focused visible text through Accessibility",
    bounds: "Window bounds",
    expired:
      "This window is too old to send. Refresh it or omit it in a new revision.",
  },
};

export interface ContextSourceProps {
  kind: ContextKind;
  session: DictationKey | null;
  view: SelectionContextView | WindowContextView | null;
  visible: boolean;
  /** Actual native feature availability; presentation only, never consent authority. */
  captureAvailable: boolean;
  modeAllowsContext: boolean;
  busy: boolean;
  unavailableReason?: string;
  /** Connection approval control supplied by the host pane; never authority. */
  consent?: ReactNode;
  onCapture: (session: DictationKey) => void;
  onRefresh: (session: DictationKey) => void;
  onOmit: (session: DictationKey) => void;
  onEditDraft: () => void;
  onRequestStatus?: (session: DictationKey) => void;
}
function sameKey(a: DictationKey | null, b: DictationKey | undefined) {
  return (
    !!a &&
    !!b &&
    a.session_id === b.session_id &&
    a.generation === b.generation &&
    a.revision_id === b.revision_id
  );
}
export function ContextSource(props: ContextSourceProps) {
  if (!props.visible || !props.session) return null;
  const view = sameKey(props.session, props.view?.session) ? props.view : null;
  return (
    <ContextSourceBody
      key={`${props.session.session_id}:${props.session.generation}:${props.session.revision_id}:${view?.preview?.context_id ?? "off"}`}
      {...props}
      view={view}
      session={props.session}
    />
  );
}
function ContextSourceBody(
  props: ContextSourceProps & { session: DictationKey },
) {
  const say = copy[props.kind];
  const preview = props.view?.phase === "ready" ? props.view.preview : null;
  const [expired, setExpired] = useState(!!preview && preview.age_ms > 30000);
  const callbacks = useRef(props);
  callbacks.current = props;
  const contextId = preview?.context_id;
  const ageMs = preview?.age_ms;
  useEffect(() => {
    if (ageMs === undefined || !props.modeAllowsContext) return;
    setExpired(ageMs > 30000);
    const timer = window.setTimeout(
      () => {
        setExpired(true);
        callbacks.current.onRequestStatus?.(callbacks.current.session);
      },
      Math.max(0, 30001 - ageMs),
    );
    return () => window.clearTimeout(timer);
  }, [
    contextId,
    ageMs,
    props.session.session_id,
    props.session.generation,
    props.session.revision_id,
    props.modeAllowsContext,
  ]);
  const text = props.modeAllowsContext && !expired ? preview : null;
  const capturing = props.view?.phase === "capturing";
  const phase = !props.modeAllowsContext
    ? "off"
    : expired
      ? "expired"
      : (props.view?.phase ?? "off");
  const disabled = props.busy || capturing;
  const stateText = !props.modeAllowsContext
    ? "Not used in Dictate or Literal"
    : phase === "off"
      ? !props.captureAvailable && props.unavailableReason
        ? props.unavailableReason
        : "Off"
      : phase === "ready"
        ? "Included for this revision"
        : phase === "capturing"
          ? say.reading
          : phase === "expired"
            ? "Refresh needed"
            : "Unavailable";
  const hasDetail =
    props.modeAllowsContext &&
    (capturing ||
      !!text ||
      phase === "expired" ||
      !!props.view?.error_message ||
      (phase !== "off" && !props.captureAvailable));
  return (
    <section
      className={`context-source ${say.className}`}
      aria-label={say.region}
    >
      <div className="row with-icon" title={say.title}>
        <span className="row-icon">
          <Icon name={say.icon} />
        </span>
        <span className="row-label">
          <span>{say.label}</span>
          <small
            className={
              phase === "ready" && props.modeAllowsContext
                ? "status-text positive"
                : undefined
            }
          >
            {stateText}
          </small>
        </span>
        {props.modeAllowsContext && (
          <span className="row-control">
            {props.consent}
            {phase === "off" ? (
              !props.consent || props.captureAvailable ? (
                <button
                  disabled={disabled || !props.captureAvailable}
                  onClick={() => props.onCapture(props.session)}
                >
                  {say.include}
                </button>
              ) : null
            ) : (
              <>
                <button
                  className="quiet"
                  disabled={props.busy && !capturing}
                  onClick={() => props.onOmit(props.session)}
                >
                  Omit in a new revision
                </button>
                <button
                  disabled={disabled || !props.captureAvailable}
                  onClick={() => props.onRefresh(props.session)}
                >
                  {say.refresh}
                </button>
              </>
            )}
          </span>
        )}
      </div>
      {hasDetail && (
        <div className="ctx-detail">
          {phase !== "off" && !props.captureAvailable && (
            <p>{props.unavailableReason || say.unavailable}</p>
          )}
          {capturing && <p role="status">{say.readingOnly}</p>}
          {text && (
            <>
              <p className="context-source-origin">
                {text.source_app} · {text.document_label} · captured{" "}
                {Math.floor(text.age_ms / 1000)}s ago, expires after 30s
              </p>
              {text.truncated && (
                <p className="context-source-notice">{say.truncated}</p>
              )}
              {"omissions" in text &&
                text.omissions.map((omission, index) => (
                  <p key={index}>{omission}</p>
                ))}
              <pre tabIndex={0} aria-label={say.included}>
                {text.text}
              </pre>
              <details>
                <summary>Source details</summary>
                <dl>
                  <dt>Capture method</dt>
                  <dd>{say.method}</dd>
                  <dt>{say.bounds}</dt>
                  <dd>
                    {text.bounds
                      ? "Reported by the source"
                      : "Unavailable from this source"}
                  </dd>
                </dl>
              </details>
            </>
          )}
          {phase === "expired" && <p role="status">{say.expired}</p>}
          {props.view?.error_message && phase !== "expired" && (
            <p role="status">{props.view.error_message}</p>
          )}
          <div className="actions">
            <button disabled={disabled} onClick={props.onEditDraft}>
              Edit draft manually
            </button>
          </div>
        </div>
      )}
    </section>
  );
}
