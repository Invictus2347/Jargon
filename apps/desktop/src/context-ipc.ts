import { call } from "./ipc";
import type {
  SelectionContextView,
  SelectionHostCommand,
  SelectionHostView,
  WindowContextView,
  WindowHostCommand,
  WindowHostView,
} from "./generated/contracts";

/** Selected text and focused window text: two context sources with one command shape. */
export type ContextKind = "selection" | "window";
export type ContextHostCommand = SelectionHostCommand | WindowHostCommand;
/** Either kind's host view; the two differ only in their context. */
export type ContextHostView = Omit<
  SelectionHostView | WindowHostView,
  "context"
> & {
  context: SelectionContextView | WindowContextView;
};

/** Native event that carries each kind's host view. */
export const contextEvent: Record<ContextKind, string> = {
  selection: "selection-context-v1",
  window: "window-context-v1",
};

export function contextCommand(
  kind: ContextKind,
  command: ContextHostCommand,
): Promise<ContextHostView> {
  return kind === "selection"
    ? call("selection_ipc", command)
    : call("window_ipc", command);
}
