import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import type { ImagePreview, PixelCrop } from "./generated/contracts";
export function ScreenshotPreviewPane({
  preview,
  privacyEpoch,
  busy,
  fetchPreview,
  onCrop,
  onConfirm,
  onCancel,
  onRefresh,
}: {
  preview: ImagePreview;
  privacyEpoch: number;
  busy: boolean;
  fetchPreview: (id: string) => Promise<number[]>;
  onCrop: (id: string, crop: PixelCrop) => Promise<void>;
  onConfirm: (id: string) => Promise<void>;
  onCancel: () => void;
  onRefresh: () => void;
}) {
  const [url, setUrl] = useState<string | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [expired, setExpired] = useState(false);
  const [error, setError] = useState("");
  const [crop, setCrop] = useState<PixelCrop>({
    x: 0,
    y: 0,
    width: preview.width,
    height: preview.height,
  });
  const epoch = useRef(0);
  useEffect(() => {
    const token = ++epoch.current;
    let objectUrl: string | null = null;
    setUrl(null);
    setLoaded(false);
    setExpired(false);
    setError("");
    setCrop({ x: 0, y: 0, width: preview.width, height: preview.height });
    const timer = window.setTimeout(() => {
      if (token !== epoch.current) return;
      ++epoch.current;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
      objectUrl = null;
      setUrl(null);
      setLoaded(false);
      setExpired(true);
    }, preview.remaining_ms);
    void fetchPreview(preview.image_id)
      .then((bytes) => {
        const pixels = new Uint8Array(bytes);
        bytes.fill(0);
        if (token !== epoch.current) {
          pixels.fill(0);
          return;
        }
        objectUrl = URL.createObjectURL(
          new Blob([pixels], { type: "image/png" }),
        );
        pixels.fill(0);
        setUrl(objectUrl);
      })
      .catch((e: unknown) => {
        if (token === epoch.current) setError(String(e));
      });
    return () => {
      supersede(epoch);
      window.clearTimeout(timer);
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [
    preview.image_id,
    preview.width,
    preview.height,
    preview.remaining_ms,
    privacyEpoch,
    fetchPreview,
  ]);
  async function perform(action: () => Promise<void>) {
    const token = epoch.current;
    try {
      await action();
    } catch (e) {
      if (token === epoch.current) setError(String(e));
    }
  }
  const renderEpoch = epoch.current;
  return (
    <section className="ctx-preview" aria-label="Screenshot preview">
      <h4>Review this screenshot</h4>
      <p>
        Source: {preview.source_app}. One window only. Final image:{" "}
        {preview.width} × {preview.height}, {preview.byte_count} bytes.
      </p>
      <p title="The bounded image may be resized. Check that small text and important details are readable. Cropping changes the image and requires a new confirmation.">
        Check that small text is readable. Cropping needs a new confirmation.
      </p>
      {error && <p role="alert">{error}</p>}
      {expired && (
        <p role="status">
          Image expired and was removed. Capture a fresh source explicitly.
        </p>
      )}
      {url && (
        <img
          src={url}
          alt="Actual window image proposed for processing"
          onLoad={() => {
            if (renderEpoch === epoch.current) setLoaded(true);
          }}
          onError={() => {
            if (renderEpoch === epoch.current) {
              setLoaded(false);
              setError(
                "The actual image preview could not be displayed. Capture a fresh source.",
              );
            }
          }}
          style={{ maxWidth: "100%", maxHeight: 360, objectFit: "contain" }}
        />
      )}
      <fieldset className="crop-fields" disabled={busy || !loaded || expired}>
        <legend>Crop in preview pixels</legend>
        {(["x", "y", "width", "height"] as const).map((field) => (
          <label key={field} className="inline">
            {field}
            <input
              type="number"
              min={field === "x" || field === "y" ? 0 : 1}
              max={
                field === "x" || field === "width"
                  ? preview.width
                  : preview.height
              }
              value={crop[field]}
              onChange={(e) =>
                setCrop({ ...crop, [field]: Number(e.target.value) })
              }
            />
          </label>
        ))}
        <button
          type="button"
          onClick={() => void perform(() => onCrop(preview.image_id, crop))}
        >
          Apply crop
        </button>
      </fieldset>
      <p>
        Confirming this preview does not grant image-processing consent or send
        a request. Review the model, destination and image permission before
        Send.
      </p>
      <div className="actions">
        <button
          type="button"
          disabled={busy || !loaded || expired}
          onClick={() => void perform(() => onConfirm(preview.image_id))}
        >
          Confirm this exact image
        </button>
        <button
          type="button"
          className="quiet"
          disabled={busy}
          onClick={onRefresh}
        >
          Capture a fresh source
        </button>
        <button type="button" className="quiet" onClick={onCancel}>
          Cancel screenshot
        </button>
      </div>
    </section>
  );
}
