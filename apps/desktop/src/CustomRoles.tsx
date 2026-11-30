import { useId, useState } from "react";
import "./JargonPanes.css";
import type {
  CustomRole,
  Preferences,
  ProfileVersion,
} from "./generated/contracts";
import { profilesUsingRole } from "./roleUse";
import {
  BUILT_IN_ROLES,
  MAX_CUSTOM_ROLES,
  ROLE_NAME_LIMIT,
  ROLE_PROMPT_LIMIT,
  charCount,
  deleteRolePatch,
  parseRoleOption,
  roleOptionValue,
  roleProblem,
} from "./roles";

type Save = (
  patch: Partial<Preferences>,
  propagateFailure?: boolean,
) => Promise<void>;

/** Role <select>. Saves perspective and custom_role_id together, one save path. */
export function PromptRoleSelect({
  preferences,
  busy,
  onSave,
  label = "Prompt role",
}: {
  preferences: Preferences | null;
  busy: boolean;
  onSave: Save;
  label?: string;
}) {
  const roles = preferences?.custom_roles ?? [];
  const value = preferences ? roleOptionValue(preferences) : "auto";
  return (
    <select
      aria-label={label}
      value={value}
      disabled={busy || !preferences}
      onChange={(e) =>
        void onSave(
          parseRoleOption(
            e.target.value,
            roles,
            preferences?.custom_role_id ?? null,
          ),
        )
      }
    >
      <optgroup label="Built-in">
        {BUILT_IN_ROLES.map((role) => (
          <option key={role.value} value={role.value}>
            {role.label}
          </option>
        ))}
      </optgroup>
      {roles.length > 0 && (
        <optgroup label="Your roles">
          {roles.map((role) => (
            <option key={role.id} value={`custom:${role.id}`}>
              {role.name}
            </option>
          ))}
        </optgroup>
      )}
    </select>
  );
}

interface Draft {
  id: string | null;
  name: string;
  prompt: string;
}

/** List, add, edit and delete saved Prompt roles. Native validation is final. */
export function CustomRolesEditor({
  preferences,
  profiles,
  busy,
  onSave,
}: {
  preferences: Preferences | null;
  profiles: ProfileVersion[];
  busy: boolean;
  onSave: Save;
}) {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const hintId = useId();
  if (!preferences) return null;
  const roles = preferences.custom_roles ?? [];
  const disabled = busy || pending;
  // Rows stay locked while a draft is open so nothing is discarded silently.
  const locked = disabled || draft !== null;
  const problem = draft ? roleProblem(draft.name, draft.prompt) : null;
  const run = async (patch: Partial<Preferences>, done: () => void) => {
    setPending(true);
    setError("");
    setNotice("");
    try {
      await onSave(patch, true);
      done();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setPending(false);
    }
  };
  const save = () => {
    if (!draft || problem) return;
    const role: CustomRole = {
      id: draft.id ?? crypto.randomUUID(),
      name: draft.name.trim(),
      prompt: draft.prompt.trim(),
    };
    const custom_roles = draft.id
      ? roles.map((r) => (r.id === role.id ? role : r))
      : [...roles, role];
    // A role you just wrote is the one you want Prompt to use: select it with
    // the same save. Editing an existing role leaves the choice alone.
    const patch: Partial<Preferences> = draft.id
      ? { custom_roles }
      : { custom_roles, perspective: "custom", custom_role_id: role.id };
    void run(patch, () => {
      setDraft(null);
      setNotice(
        draft.id
          ? `Saved ${role.name}.`
          : `Saved. Prompt now writes as ${role.name}.`,
      );
    });
  };
  const counter = (used: number, limit: number) => (
    <span
      className={`status-text ${used > limit ? "caution" : ""}`}
      aria-live="polite"
    >
      {used} / {limit}
    </span>
  );
  return (
    <section className="section jp-pane" aria-labelledby="custom-roles-heading">
      <h2 className="section-label" id="custom-roles-heading">
        Your roles
      </h2>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <p className="sr-only" role="status">
        {notice}
      </p>
      {notice && (
        <p className="footnote" aria-hidden="true">
          {notice}
        </p>
      )}
      <ul className="group">
        {roles.length === 0 && (
          <li className="row empty-row">
            <span className="row-label">
              <span>No roles of your own yet</span>
              <small>
                Describe who Prompt should write as. A new role is selected as
                the Prompt role when you save it.
              </small>
            </span>
          </li>
        )}
        {roles.map((role) => {
          const users = profilesUsingRole(profiles, role.id);
          return (
            <li key={role.id} className="row wrap" aria-label={role.name}>
              <span className="row-label">
                <span>{role.name}</span>
                <small>{role.prompt.split("\n")[0].slice(0, 90)}</small>
                {confirming === role.id && users.length > 0 && (
                  <small className="status-text caution" role="alert">
                    Used by {users.join(", ")}.{" "}
                    {users.length === 1 ? "That profile" : "Those profiles"}{" "}
                    will show "Missing role" until you choose another.
                  </small>
                )}
              </span>
              <span className="row-control">
                {preferences.perspective === "custom" &&
                  preferences.custom_role_id === role.id && (
                    <span className="badge positive">In use</span>
                  )}
                {confirming === role.id ? (
                  <>
                    <button
                      className="danger"
                      disabled={disabled}
                      aria-label={`Delete role ${role.name}`}
                      onClick={() =>
                        void run(deleteRolePatch(preferences, role.id), () =>
                          setConfirming(null),
                        )
                      }
                    >
                      Delete role
                    </button>
                    <button
                      className="quiet"
                      disabled={pending}
                      aria-label={`Keep role ${role.name}`}
                      onClick={() => setConfirming(null)}
                    >
                      Keep
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      disabled={locked}
                      aria-label={`Edit role ${role.name}`}
                      onClick={() => {
                        setError("");
                        setConfirming(null);
                        setDraft({
                          id: role.id,
                          name: role.name,
                          prompt: role.prompt,
                        });
                      }}
                    >
                      Edit
                    </button>
                    <button
                      className="quiet"
                      disabled={locked}
                      aria-label={`Delete role ${role.name}`}
                      onClick={() => {
                        setError("");
                        setConfirming(role.id);
                      }}
                    >
                      Delete
                    </button>
                  </>
                )}
              </span>
            </li>
          );
        })}
      </ul>
      {!draft && (
        <div className="jp-actions">
          <button
            type="button"
            disabled={disabled || roles.length >= MAX_CUSTOM_ROLES}
            onClick={() => {
              setError("");
              setConfirming(null);
              setDraft({ id: null, name: "", prompt: "" });
            }}
          >
            New role
          </button>
          {roles.length >= MAX_CUSTOM_ROLES && (
            <span className="status-text">Up to {MAX_CUSTOM_ROLES} roles.</span>
          )}
        </div>
      )}
      {draft && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <div className="group">
            <label className="row">
              <span className="row-label">
                <span>Name</span>
                {counter(charCount(draft.name), ROLE_NAME_LIMIT)}
              </span>
              <input
                value={draft.name}
                disabled={disabled}
                aria-label="Role name"
                placeholder="Customer support lead"
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              />
            </label>
            <label className="row stack">
              <span className="row-label">
                <span>Instructions</span>
                <small>How Prompt should think and write for this role.</small>
              </span>
              <textarea
                rows={6}
                value={draft.prompt}
                disabled={disabled}
                aria-label="Role instructions"
                onChange={(e) => setDraft({ ...draft, prompt: e.target.value })}
              />
              {counter(charCount(draft.prompt), ROLE_PROMPT_LIMIT)}
            </label>
          </div>
          <div className="jp-actions">
            {problem && (
              <span className="status-text" id={hintId} role="status">
                {problem}
              </span>
            )}
            <button
              type="button"
              className="quiet"
              disabled={pending}
              onClick={() => {
                setError("");
                setDraft(null);
              }}
            >
              Cancel
            </button>
            <button
              className="primary"
              disabled={disabled || problem !== null}
              aria-describedby={problem ? hintId : undefined}
            >
              Save role
            </button>
          </div>
        </form>
      )}
    </section>
  );
}
