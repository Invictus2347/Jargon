// The one place the Anthropic pane asks for the account's model list. The pane
// calls this only from its "Change model" click handler, never on mount or on a
// timer, so no request is made until the user asks (scripts/model-choice.test.mjs
// checks both this function and that structure).
import { call } from "./ipc";
import type { ListedModel } from "./modelChoice";

/** One authenticated list request, made by the native side with the stored key. */
export function requestModelList(): Promise<ListedModel[]> {
  return call<{ kind: "list_models" }, ListedModel[]>("anthropic_ipc", {
    kind: "list_models",
  });
}
