import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { shortcutCapture } from "./shellIpc";
import {
  NATIVE_CODES,
  detectPlatform,
  heldParts,
  recordDown,
  recordUp,
  shortcutParts,
  shortcutWarnings,
  spokenHeld,
  spokenShortcut,
  startRecording,
  type Capture,
  type Recording,
} from "./shortcut";
import "./ShortcutRecorder.css";

export function Keycaps({ parts }: { parts: string[] }) {
  return (
    <span className="keycaps" aria-hidden="true">
      {parts.map((part, i) => (
        <kbd key={`${part}-${i}`} className="keycap">
          {part}
        </kbd>
      ))}
    </span>
  );
}

interface Props {
  label: string;
  value: string | null;
  onChange: (accelerator: string | null) => void | Promise<void>;
  disabled?: boolean;
  /** Optional shortcuts can be cleared. */
  clearable?: boolean;
  emptyLabel?: string;
  /** DOM id of the field, so a "Fix" elsewhere can focus it. */
  id?: string;
}

/**
 * Click, press the combination, done. Any two keys work: a modifier with any
 * key (saved as soon as the key goes down), two ordinary keys pressed together
 * (saved when the second goes down), or two or more modifiers alone (saved when
 * they are released). fn/Globe and Caps Lock come from the native shell.
 * Escape on its own or leaving the field cancels. The stored value keeps the
 * accelerator format ("Alt+Space"); only the keycaps are platform-aware.
 */
export function ShortcutRecorder({
  label,
  value,
  onChange,
  disabled,
  clearable,
  emptyLabel = "Not set",
  id,
}: Props) {
  const [recording, setRecording] = useState(false);
  const [held, setHeld] = useState<Recording>(startRecording);
  const [hint, setHint] = useState("");
  // Spoken status for assistive tech: the keycaps are glyphs, so every state
  // change is also announced in words through the polite live region below.
  const [announcement, setAnnouncement] = useState("");
  const recordingRef = useRef(false);
  // Keys held now and the widest modifier set held together (see recordDown).
  const recRef = useRef<Recording>(startRecording());
  const fieldRef = useRef<HTMLButtonElement>(null);

  const stop = useCallback(async (cancelled = false) => {
    if (!recordingRef.current) return;
    if (cancelled) setAnnouncement("Recording cancelled.");
    recordingRef.current = false;
    setRecording(false);
    recRef.current = startRecording();
    setHeld(recRef.current);
    await shortcutCapture(false).catch(() => {});
  }, []);

  // Never leave the global hotkeys released if this unmounts mid-recording.
  useEffect(
    () => () => {
      if (recordingRef.current) void shortcutCapture(false).catch(() => {});
    },
    [],
  );
  useEffect(() => {
    if (disabled) void stop();
  }, [disabled, stop]);

  const start = async () => {
    if (disabled || recordingRef.current) return;
    recordingRef.current = true;
    setRecording(true);
    setHint("");
    setAnnouncement(
      `Recording ${label}. Press the new shortcut, or Escape to cancel.`,
    );
    // macOS WebKit does not focus a button on click, so focus it explicitly.
    fieldRef.current?.focus();
    await shortcutCapture(true).catch(() => {});
  };

  const accept = async (accelerator: string | null) => {
    await stop();
    setAnnouncement(
      accelerator
        ? `${label} set to ${spokenShortcut(accelerator)}.`
        : `${label} cleared.`,
    );
    if (accelerator !== value) await onChange(accelerator);
  };
  const acceptRef = useRef(accept);
  acceptRef.current = accept;

  // Listen on the window while recording: the keys must be captured wherever
  // focus is, because WebKit may leave it on the page body after a click.
  useEffect(() => {
    if (!recording) return;
    const apply = (step: { rec: Recording; capture: Capture }) => {
      recRef.current = step.rec;
      setHeld(step.rec);
      const capture = step.capture;
      if (!capture) return;
      if (capture.kind === "cancel") void stop(true);
      else if (capture.kind === "accelerator")
        void acceptRef.current(capture.accelerator);
      else {
        setHint(capture.message);
        setAnnouncement(capture.message);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.repeat || NATIVE_CODES.includes(event.code)) return;
      apply(recordDown(recRef.current, event.code));
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (NATIVE_CODES.includes(event.code)) return;
      apply(recordUp(recRef.current, event.code));
    };
    // fn/Globe and Caps Lock, which the WebView does not report as held keys.
    let unlisten: (() => void) | null = null;
    let disposed = false;
    void listen<{ code: string; down: boolean }>(
      "shortcut-capture-key-v1",
      ({ payload }) => {
        if (!recordingRef.current) return;
        apply(
          payload.down
            ? recordDown(recRef.current, payload.code)
            : recordUp(recRef.current, payload.code),
        );
      },
    )
      .then((stopListening) => {
        if (disposed) stopListening();
        else unlisten = stopListening;
      })
      .catch(() => {});
    const onPointerDown = (event: PointerEvent) => {
      if (!fieldRef.current?.contains(event.target as Node)) void stop(true);
    };
    const onWindowBlur = () => void stop(true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      disposed = true;
      unlisten?.();
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("blur", onWindowBlur);
    };
  }, [recording, stop]);

  const platform = detectPlatform();
  const heldCaps = heldParts(held, platform);
  const warnings = recording ? [] : shortcutWarnings(value, platform);
  return (
    <span className="shortcut-recorder" data-recording={recording}>
      <button
        ref={fieldRef}
        id={id}
        type="button"
        className="shortcut-field"
        aria-label={
          recording
            ? `${label}, recording${heldCaps.length ? `, ${spokenHeld(held, platform)} held` : ""}`
            : `${label}: ${value ? spokenShortcut(value, platform) : emptyLabel}`
        }
        aria-description={
          recording
            ? undefined
            : "Activate, then press the new shortcut. Escape cancels."
        }
        aria-pressed={recording}
        disabled={disabled}
        onClick={() => (recording ? void stop(true) : void start())}
      >
        {recording ? (
          <>
            {heldCaps.length > 0 && <Keycaps parts={heldCaps} />}
            <span className="shortcut-prompt">
              {hint ||
                (held.mods.length
                  ? held.mods.length < 2
                    ? "+ a key, or another modifier"
                    : "+ a key, or release to save"
                  : "Press any two keys")}
            </span>
          </>
        ) : value ? (
          <Keycaps parts={shortcutParts(value, platform)} />
        ) : (
          <span className="shortcut-prompt">{emptyLabel}</span>
        )}
      </button>
      {clearable && value && !recording && (
        <button
          type="button"
          className="shortcut-clear"
          aria-label={`Clear ${label.toLowerCase()}`}
          disabled={disabled}
          onClick={() => {
            setAnnouncement(`${label} cleared.`);
            void onChange(null);
          }}
        >
          <span aria-hidden="true">×</span>
        </button>
      )}
      <span className="sr-only" role="status" aria-live="polite">
        {announcement}
      </span>
      {warnings.length > 0 && (
        <span className="shortcut-warnings" role="note">
          {warnings.map((warning) => (
            <small key={warning}>{warning}</small>
          ))}
        </span>
      )}
    </span>
  );
}
