import { useEffect, useRef, useState } from "react";
import { useLatest } from "./useLatest";
import { supersede } from "./supersede";
import { Icon } from "./Icons";
import type { OcrView } from "./generated/contracts";

export function OcrContextPane({
  view,
  sourceQualified,
  privacyEpoch,
  busy,
  onCapture,
  onSelect,
  onConfirm,
  onCancel,
  onOmit,
}: {
  view: OcrView;
  sourceQualified: boolean;
  privacyEpoch: number;
  busy: boolean;
  onCapture: () => Promise<void>;
  onSelect: (previewId: string, regionIds: number[]) => Promise<void>;
  onConfirm: (previewId: string) => Promise<void>;
  onCancel: () => void;
  onOmit: () => void;
}) {
  const details = useRef<HTMLDetailsElement>(null);
  const [allowed, setAllowed] = useState(false);
  const [expired, setExpired] = useState(false);
  const [error, setError] = useState("");
  const preview = view.preview;
  const previousPrivacy = useRef(privacyEpoch);
  const operationEpoch = useRef(0);
  const [hiddenPreview, setHiddenPreview] = useState<string | null>(null);
  const privacyChanged = previousPrivacy.current !== privacyEpoch;
  // The preview on screen when privacy changes; a new preview never re-runs it.
  const shownPreview = useLatest(preview?.id ?? null);
  useEffect(() => {
    ++operationEpoch.current;
    if (previousPrivacy.current !== privacyEpoch)
      setHiddenPreview(shownPreview.current);
    previousPrivacy.current = privacyEpoch;
    setAllowed(false);
    setError("");
    return () => {
      supersede(operationEpoch);
    };
  }, [privacyEpoch, shownPreview]);
  const previewId = preview?.id;
  const remaining = preview?.remaining_ms;
  useEffect(() => {
    setExpired(false);
    if (previewId === undefined || remaining === undefined) return;
    const timer = window.setTimeout(() => setExpired(true), remaining);
    return () => window.clearTimeout(timer);
  }, [previewId, remaining]);
  useEffect(() => {
    if (
      view.phase === "capturing" ||
      view.phase === "ready" ||
      error ||
      view.error
    )
      details.current?.setAttribute("open", "");
  }, [view.phase, view.error, error]);
  const run = (action: () => Promise<void>) => {
    setError("");
    const epoch = operationEpoch.current;
    void action().catch(() => {
      if (epoch === operationEpoch.current)
        setError(
          "OCR could not complete. Select text or explicitly try again.",
        );
    });
  };
  const stateText = !sourceQualified
    ? "No capture source on this device"
    : view.phase === "capturing"
      ? "Reading text locally…"
      : view.phase === "ready"
        ? "Text ready to review"
        : view.phase === "expired"
          ? "Expired"
          : view.phase === "unavailable"
            ? "Unavailable"
            : "Off";
  return (
    <details className="row-expander" ref={details}>
      <summary
        className="row with-icon"
        title="Reads the text in one window on this Mac. The image never leaves this device. Allow the next capture, click into the window, then choose “Read focused window with local OCR” from the Jargon menu bar icon."
      >
        <span className="row-icon">
          <Icon name="eye" />
        </span>
        <span className="row-label">
          <span>Window text (local OCR)</span>
          <small>{stateText}</small>
        </span>
        <span className="row-control" />
      </summary>
      <div
        className="disclosure-body ctx-detail"
        role="group"
        aria-label="Local window OCR"
      >
        <p>
          The image stays on this Mac. Allow the next capture, click into the
          window, then choose “Read focused window with local OCR” from the
          Jargon menu bar icon.
        </p>
        {!sourceQualified && (
          <p role="status">
            Jargon can’t read windows on this Mac right now. Paste the text into
            your draft instead.
          </p>
        )}
        <label className="inline">
          <input
            type="checkbox"
            className="check"
            checked={allowed}
            disabled={busy || !sourceQualified}
            onChange={(e) => setAllowed(e.target.checked)}
          />
          Allow local OCR for this capture
        </label>
        <div className="actions">
          <button
            disabled={!allowed || busy || !sourceQualified}
            onClick={() => {
              setAllowed(false);
              run(onCapture);
            }}
          >
            Allow next OCR capture
          </button>
          {busy && <button onClick={onCancel}>Cancel OCR</button>}
        </div>
        {view.phase === "capturing" && (
          <p role="status">Reading text locally…</p>
        )}
        {(error || view.error) && (
          <p role="alert">
            {error ||
              (view.error === "source_denied"
                ? "Jargon can’t read this window. It never reads password fields, password managers or the lock screen."
                : view.error === "no_text"
                  ? "No readable text was found in that window."
                  : "Reading the window didn’t work this time. Allow the next capture and try again.")}
          </p>
        )}
        {preview &&
          !expired &&
          !privacyChanged &&
          preview.id !== hiddenPreview && (
            <>
              <p>
                Source: {preview.source_app}. {preview.pixel_width} ×{" "}
                {preview.pixel_height} pixels.
              </p>
              <p>{preview.uncertainty_notice}</p>
              {preview.truncated && (
                <p role="status">
                  Some text was omitted to stay within the context limit.
                </p>
              )}
              <fieldset disabled={busy}>
                <legend>Text included in this request</legend>
                {preview.regions.map((region) => (
                  <label key={region.id} className="inline ocr-region">
                    <input
                      type="checkbox"
                      className="check"
                      checked={preview.included_region_ids.includes(region.id)}
                      onChange={(e) =>
                        run(() =>
                          onSelect(
                            preview.id,
                            e.target.checked
                              ? [...preview.included_region_ids, region.id]
                              : preview.included_region_ids.filter(
                                  (id) => id !== region.id,
                                ),
                          ),
                        )
                      }
                    />
                    <span>
                      {region.text}{" "}
                      <small>
                        Recognition confidence:{" "}
                        {Math.round(region.confidence * 100)}%. Region:{" "}
                        {Math.round(region.x * 100)}%,{" "}
                        {Math.round(region.y * 100)}%.
                      </small>
                    </span>
                  </label>
                ))}
              </fieldset>
              <div className="actions">
                <button
                  disabled={
                    busy ||
                    preview.confirmed ||
                    preview.included_region_ids.length === 0
                  }
                  onClick={() => run(() => onConfirm(preview.id))}
                >
                  {preview.confirmed
                    ? "Text reviewed"
                    : "Confirm reviewed text"}
                </button>
              </div>
            </>
          )}
        {expired && (
          <p role="status">
            The OCR source expired. Capture again explicitly or continue without
            it.
          </p>
        )}
        <div className="actions">
          <button className="quiet" disabled={busy} onClick={onOmit}>
            Continue without OCR
          </button>
        </div>
      </div>
    </details>
  );
}
