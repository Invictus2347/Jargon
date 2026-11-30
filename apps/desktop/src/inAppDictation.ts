// Dictation finished while Jargon itself was focused: type it into the focused
// field here (native paste never targets Jargon's own process). The reply tells
// the runtime whether to show "Inserted" or copy the text instead. A field marked
// data-dictation-keep-session (first-run practice) keeps the finished session
// open so it can still be rewritten; the field's owner dismisses it afterwards.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

const TEXT_INPUTS = new Set(["text", "search", "email", "url", "tel", ""]);

function editable(el: Element | null): el is HTMLElement {
  if (el instanceof HTMLTextAreaElement) return !el.disabled && !el.readOnly;
  if (el instanceof HTMLInputElement)
    return TEXT_INPUTS.has(el.type) && !el.disabled && !el.readOnly;
  return el instanceof HTMLElement && el.isContentEditable;
}

export function installInAppDictation(): void {
  void listen<{ request: number; text: string }>(
    "dictation-insert-v1",
    ({ payload }) => {
      const target = document.activeElement;
      // execCommand keeps native undo and fires input events React listens to.
      const inserted =
        document.hasFocus() &&
        editable(target) &&
        document.execCommand("insertText", false, payload.text);
      const keepSession =
        inserted &&
        target instanceof HTMLElement &&
        target.closest("[data-dictation-keep-session]") !== null;
      void invoke("dictation_insert_result", {
        request: payload.request,
        inserted,
        keepSession,
      });
    },
  );
}
