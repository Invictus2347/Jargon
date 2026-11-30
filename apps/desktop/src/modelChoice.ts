// Pure rules for choosing a model from a provider's own list. No React or Tauri
// imports, so node:test can load it.
//
// The list comes from the provider's Models API
// (https://platform.claude.com/docs/en/api/models/list), fetched only when the
// user asks for it with a key already stored. The default is the pin Jargon
// shipped with, so nobody changes model silently; the only model Jargon's
// request shape has been run against is that default, and the rest say so.
//
// If the account's list does not contain the model in use, the user is told and
// picks another; nothing is chosen on their behalf.

export interface ListedModel {
  id: string;
  displayName: string;
  /** "active" or "deprecated"; retired models never reach the UI. */
  lifecycle: string;
  /** The provider's own `capabilities.image_input.supported`; absent when it did not say. */
  imageInput?: boolean | null;
}

interface ModelOption {
  id: string;
  label: string;
  /** Short plain-text qualifiers shown after the name. */
  notes: string[];
}

/** The model in use: the saved choice, else the default. */
export function effectiveModel(
  saved: string | null | undefined,
  defaultModel: string,
): string {
  return saved && saved.length > 0 ? saved : defaultModel;
}

/**
 * The picker's options. The model in use and the default are always present,
 * even when the list is empty or does not contain them, so choosing can never
 * strand the user without a way back.
 */
export function modelOptions(
  listed: ListedModel[],
  current: string,
  defaultModel: string,
): ModelOption[] {
  const seen = new Set<string>();
  const options: ModelOption[] = [];
  const add = (id: string, label: string, lifecycle?: string) => {
    if (seen.has(id)) return;
    seen.add(id);
    const notes: string[] = [];
    if (id === defaultModel) notes.push("Jargon default");
    else notes.push("Not yet tested with Jargon");
    // Command attaches a screenshot only for a model that reads images, and the account's
    // own list says which. The pinned default's image input is documented.
    const vision = known(id)?.imageInput ?? (id === defaultModel ? true : null);
    if (vision === true) notes.push("Reads images");
    else if (vision === false) notes.push("Text only");
    if (lifecycle === "deprecated") notes.push("Deprecated by the provider");
    if (listed.length > 0 && !listed.some((m) => m.id === id))
      notes.push("Not in your account's list");
    options.push({ id, label, notes });
  };
  function known(id: string) {
    return listed.find((m) => m.id === id);
  }
  add(
    current,
    known(current)?.displayName ?? current,
    known(current)?.lifecycle,
  );
  add(
    defaultModel,
    known(defaultModel)?.displayName ?? defaultModel,
    known(defaultModel)?.lifecycle,
  );
  for (const model of listed) add(model.id, model.displayName, model.lifecycle);
  return options;
}

export function optionText(option: ModelOption): string {
  return option.notes.length > 0
    ? `${option.label} (${option.notes.join(", ")})`
    : option.label;
}

/**
 * What to tell the user when the account's list does not offer the model in use. The model
 * is never changed for them: they pick one the list offers.
 */
export function missingModelNote(
  listed: ListedModel[] | null,
  current: string,
): string | null {
  if (!listed || listed.length === 0 || listed.some((m) => m.id === current))
    return null;
  return "Your account's list does not include this model. Choose one it offers.";
}
