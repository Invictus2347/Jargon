import type {
  CustomRole,
  Perspective,
  Preferences,
} from "./generated/contracts";

/** Native limits (crates/jargon-vault validate_custom_roles). Native stays authoritative. */
export const MAX_CUSTOM_ROLES = 24;
export const ROLE_NAME_LIMIT = 60;
export const ROLE_PROMPT_LIMIT = 2000;

export const BUILT_IN_ROLES: {
  value: Exclude<Perspective, "custom">;
  label: string;
}[] = [
  { value: "auto", label: "General prompt engineer" },
  { value: "software_engineer", label: "Software engineer" },
  { value: "founder", label: "Founder" },
  { value: "web_designer", label: "Designer" },
  { value: "marketer", label: "Marketer" },
  { value: "physician", label: "Physician / doctor" },
  { value: "lawyer", label: "Lawyer" },
  { value: "researcher", label: "Researcher / academic" },
  { value: "product_manager", label: "Product manager" },
  { value: "writer", label: "Writer" },
  { value: "game_developer", label: "Game developer" },
  { value: "agentic_engineer", label: "AI / agentic engineer" },
  { value: "social_media_creator", label: "Social media & AI content creator" },
  { value: "data_analyst", label: "Data analyst / scientist" },
  { value: "devops_engineer", label: "DevOps / SRE" },
  { value: "ai_visual_creator", label: "AI image & video creator" },
  { value: "security_engineer", label: "Security engineer" },
];
const BUILT_IN_LABEL = new Map<string, string>(
  BUILT_IN_ROLES.map((role) => [role.value, role.label]),
);

type RoleChoice = Pick<Preferences, "perspective" | "custom_role_id">;
type RoleLibrary = Pick<Preferences, "custom_roles"> & RoleChoice;

/** Display name for a perspective, using the saved role's name for Custom. */
export function roleLabel(
  perspective: string,
  customRoleId: string | null | undefined,
  customRoles: readonly CustomRole[],
): string {
  if (perspective === "custom") {
    const found = customRoles.find((role) => role.id === customRoleId);
    return found ? found.name : "Custom role";
  }
  const built = BUILT_IN_LABEL.get(perspective);
  if (built) return built;
  const text = perspective.replaceAll("_", " ");
  return text ? text[0].toUpperCase() + text.slice(1) : text;
}

/** The single <select> value for a saved choice. */
export function roleOptionValue(choice: RoleChoice): string {
  return choice.perspective === "custom" && choice.custom_role_id
    ? `custom:${choice.custom_role_id}`
    : choice.perspective;
}

/** Split a <select> value into the pair that is always saved together. */
export function parseRoleOption(
  value: string,
  customRoles: readonly CustomRole[],
  remembered: string | null,
): RoleChoice {
  if (value.startsWith("custom:"))
    return { perspective: "custom", custom_role_id: value.slice(7) };
  return {
    perspective: value as Perspective,
    // Built-ins remember the last custom role only while it still exists.
    custom_role_id: customRoles.some((role) => role.id === remembered)
      ? remembered
      : null,
  };
}

/** Preferences patch that removes a role and leaves nothing pointing at it. */
export function deleteRolePatch(
  preferences: RoleLibrary,
  id: string,
): Pick<Preferences, "custom_roles" | "perspective" | "custom_role_id"> {
  const custom_roles = preferences.custom_roles.filter((r) => r.id !== id);
  const selected =
    preferences.perspective === "custom" && preferences.custom_role_id === id;
  return {
    custom_roles,
    perspective: selected ? "auto" : preferences.perspective,
    custom_role_id:
      preferences.custom_role_id === id ? null : preferences.custom_role_id,
  };
}

const countChars = (text: string) => [...text].length;
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/;
const CONTROL_EXCEPT_LAYOUT = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/;

/** Client-side mirror of native validation, for disabling Save and counters. */
export function roleProblem(name: string, prompt: string): string | null {
  if (!name.trim()) return "Give the role a name.";
  if (countChars(name) > ROLE_NAME_LIMIT)
    return `Name is over ${ROLE_NAME_LIMIT} characters.`;
  if (CONTROL.test(name)) return "Name cannot contain line breaks or tabs.";
  if (name.includes("user_role_brief>"))
    return "Name cannot contain the text user_role_brief>.";
  if (!prompt.trim()) return "Write the role's instructions.";
  if (countChars(prompt) > ROLE_PROMPT_LIMIT)
    return `Instructions are over ${ROLE_PROMPT_LIMIT} characters.`;
  if (CONTROL_EXCEPT_LAYOUT.test(prompt))
    return "Instructions contain a character that cannot be saved.";
  if (prompt.includes("user_role_brief>"))
    return "Instructions cannot contain the text user_role_brief>.";
  return null;
}

export const charCount = countChars;

/** Receipt label: a custom role shows its saved name instead of "Custom". */
export function receiptRoleLabel(receipt: {
  selected_perspective: string;
  selected_role_name?: string | null;
}): string {
  return (
    receipt.selected_role_name ??
    roleLabel(receipt.selected_perspective, null, [])
  );
}
