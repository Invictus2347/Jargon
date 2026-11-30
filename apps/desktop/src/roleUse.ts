import type {
  CustomRole,
  Preferences,
  ProfileReply,
  ProfileVersion,
  ResolvedProfile,
} from "./generated/contracts";
import { roleLabel } from "./roles";

/** Latest saved version of each profile that has not been deleted. */
export function currentProfiles(
  reply: Pick<ProfileReply, "snapshot"> | null,
): ProfileVersion[] {
  const items = new Map<string, ProfileVersion>();
  for (const version of reply?.snapshot.versions ?? [])
    items.set(version.id, version);
  return [...items.values()].filter((v) => !v.deleted);
}

/** Names of the saved profiles that select this custom role. */
export function profilesUsingRole(
  versions: readonly ProfileVersion[],
  roleId: string,
): string[] {
  const latest = new Map<string, ProfileVersion>();
  for (const version of versions) latest.set(version.id, version);
  return [...latest.values()]
    .filter(
      (v) =>
        !v.deleted &&
        v.draft.values.perspective === "custom" &&
        v.draft.values.custom_role_id === roleId,
    )
    .map((v) => v.draft.name);
}

/** True when a Custom choice names no saved role (deleted, or never chosen). */
export function roleIsMissing(
  choice: { perspective: string; custom_role_id?: string | null },
  customRoles: readonly CustomRole[],
): boolean {
  return (
    choice.perspective === "custom" &&
    !customRoles.some((role) => role.id === choice.custom_role_id)
  );
}

/**
 * The role Prompt mode will actually use. An active profile (non-null receipt)
 * overrides the personal default, so its values win and its name is returned.
 */
export function effectiveRole(
  preferences: Pick<
    Preferences,
    "perspective" | "custom_role_id" | "custom_roles"
  > | null,
  resolved: Pick<ResolvedProfile, "values" | "receipt"> | null,
): { label: string; profileName: string | null } | null {
  if (!preferences) return null;
  const profile = resolved?.receipt ? resolved : null;
  const source = profile ? profile.values : preferences;
  return {
    label: roleIsMissing(source, preferences.custom_roles)
      ? "Missing role"
      : roleLabel(
          source.perspective,
          source.custom_role_id,
          preferences.custom_roles,
        ),
    profileName: profile?.receipt?.name ?? null,
  };
}
