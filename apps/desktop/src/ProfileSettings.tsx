import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import { profileCommand } from "./ipc";
import "./JargonPanes.css";
import {
  BUILT_IN_ROLES,
  parseRoleOption,
  roleLabel,
  roleOptionValue,
} from "./roles";
import { currentProfiles, roleIsMissing } from "./roleUse";
import type {
  CustomRole,
  ProfileCommand,
  ProfileDraft,
  ProfileReply,
  ProfileValues,
  ProfileVersion,
} from "./generated/contracts";
const neutral: ProfileValues = {
  level: "low",
  perspective: "auto",
  custom_role_id: null,
  intent: "fluent_writing",
  tone: "preserve",
  format: "preserve",
  length: "preserve",
  locale: "en-US",
};
const fresh = (): ProfileDraft => ({
  name: "",
  scope: { kind: "personal" },
  values: { ...neutral },
  enabled: false,
});
const OUTPUT_LABEL: Record<string, string> = {
  fluent_writing: "People",
  prompt: "AI prompts",
};
function human(value: string): string {
  if (value === "preserve") return "Keep mine";
  if (value === "en-US") return "English (US)";
  if (value === "en-GB") return "English (UK)";
  if (OUTPUT_LABEL[value]) return OUTPUT_LABEL[value];
  const text = value.replaceAll("_", " ");
  return text[0].toUpperCase() + text.slice(1);
}
export function ProfileSettings({
  busy,
  privacyEpoch,
  selectedDomain,
  onSelectDomain,
  legacyRules,
  onDisableLegacy,
  customRoles,
  onReply,
}: {
  busy: boolean;
  privacyEpoch: number;
  customRoles: CustomRole[];
  onReply?: (reply: ProfileReply | null) => void;
  selectedDomain: string | null;
  onSelectDomain: (domain: string | null) => Promise<void>;
  legacyRules: { id: string; body: string; enabled: boolean }[];
  onDisableLegacy: (ids: string[]) => Promise<void>;
}) {
  const [reply, setReply] = useState<ProfileReply | null>(null);
  const [draft, setDraft] = useState<ProfileDraft | null>(null);
  const [editing, setEditing] = useState<ProfileVersion | null>(null);
  const [review, setReview] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const [conversion, setConversion] = useState(false);
  const [converted, setConverted] = useState(false);
  const epoch = useRef(0);
  useEffect(() => {
    const token = ++epoch.current;
    setReply(null);
    setDraft(null);
    setEditing(null);
    setReview(false);
    setPending(false);
    setError("");
    setConversion(false);
    setConverted(false);
    void profileCommand({ kind: "get" })
      .then((value) => {
        if (token !== epoch.current) return;
        setReply(value);
        onReply?.(value);
      })
      .catch((e: unknown) => {
        if (token === epoch.current) setError(String(e));
      });
    return () => {
      supersede(epoch);
    };
  }, [privacyEpoch, selectedDomain, onReply]);
  async function act(command: ProfileCommand) {
    if (pending) return;
    const token = epoch.current;
    setPending(true);
    setError("");
    try {
      const value = await profileCommand(command);
      if (token !== epoch.current) return;
      setReply(value);
      onReply?.(value);
      if (command.kind === "save") {
        setDraft(null);
        setEditing(null);
        setReview(false);
        if (conversion) setConverted(true);
      }
    } catch (e) {
      if (token === epoch.current) setError(String(e));
    } finally {
      if (token === epoch.current) setPending(false);
    }
  }
  const disabled = busy || pending || !reply;
  const legacy = legacyRules.filter((rule) => rule.enabled);
  const change = (key: keyof ProfileValues, value: string) => {
    if (!draft) return;
    // A role is one choice stored as perspective plus custom_role_id (null for built-ins).
    const patch =
      key === "perspective"
        ? parseRoleOption(value, customRoles, null)
        : { [key]: value };
    setDraft({ ...draft, values: { ...draft.values, ...patch } });
  };
  const show = (values: ProfileValues, key: keyof ProfileValues) =>
    key === "perspective"
      ? roleIsMissing(values, customRoles)
        ? "Missing role"
        : roleLabel(values.perspective, values.custom_role_id, customRoles)
      : human(String(values[key] ?? ""));
  const profiles = currentProfiles(reply);
  const choiceFields = [
    ["level", "Enhancement", ["low", "medium", "high"]],
    [
      "perspective",
      "Prompt role",
      [
        ...BUILT_IN_ROLES.map((role) => role.value as string),
        ...customRoles.map((role) => `custom:${role.id}`),
      ],
    ],
    ["intent", "Write for", ["fluent_writing", "prompt"]],
    ["tone", "Tone", ["preserve", "neutral", "warm", "direct", "formal"]],
    ["format", "Format", ["preserve", "paragraphs", "bullets", "numbered"]],
    ["length", "Length", ["preserve", "concise", "expanded"]],
    ["locale", "Language", ["en-US", "en-GB"]],
  ] as [keyof ProfileValues, string, string[]][];
  const choiceRow = ([key, label, choices]: [
    keyof ProfileValues,
    string,
    string[],
  ]) => {
    const missing =
      key === "perspective" &&
      !!draft &&
      roleIsMissing(draft.values, customRoles);
    // Custom with no id has no option to show: ask for a choice instead.
    const current =
      key === "perspective" && draft
        ? draft.values.perspective === "custom" && !draft.values.custom_role_id
          ? ""
          : roleOptionValue(draft.values)
        : String(draft?.values[key] ?? "");
    // A role that was deleted after this profile saved it stays visible, so it is not silently swapped.
    const shown =
      !current || choices.includes(current) ? choices : [...choices, current];
    return (
      <label className="row" key={key}>
        <span className="row-label">
          <span>{label}</span>
          {key === "perspective" && (
            <small>Only applies when Write for is AI prompts.</small>
          )}
          {missing && (
            <small className="status-text caution" role="alert">
              Missing role — choose another
            </small>
          )}
        </span>
        <select
          value={current}
          disabled={disabled}
          onChange={(e) => change(key, e.target.value)}
        >
          {!current && (
            <option value="" disabled>
              Choose a role…
            </option>
          )}
          {shown.map((choice) => (
            <option key={choice} value={choice}>
              {key === "perspective"
                ? choice.startsWith("custom:")
                  ? (customRoles.find((role) => role.id === choice.slice(7))
                      ?.name ?? "Missing role")
                  : roleLabel(choice, null, [])
                : human(choice)}
            </option>
          ))}
        </select>
      </label>
    );
  };
  return (
    <section className="jp-pane" aria-label="Writing profiles">
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <div className="group">
        {reply && (
          <div className="row" role="status">
            <span className="row-label">
              <span>In use now</span>
              <small>
                {human(reply.resolved.values.level)} ·{" "}
                {show(reply.resolved.values, "perspective")}
              </small>
            </span>
            <span className="row-value">
              {reply.resolved.receipt?.name ?? "Your defaults"}
            </span>
          </div>
        )}
        <label className="row">
          <span className="row-label">
            <span>Topic</span>
          </span>
          <select
            disabled={disabled}
            value={selectedDomain ?? ""}
            onChange={(e) => {
              const token = epoch.current;
              const domain = e.target.value || null;
              setPending(true);
              setError("");
              void onSelectDomain(domain)
                .catch((e: unknown) => {
                  if (token === epoch.current) setError(String(e));
                })
                .finally(() => {
                  if (token === epoch.current) setPending(false);
                });
            }}
          >
            <option value="">Anything</option>
            {[
              ...new Set([
                ...(selectedDomain ? [selectedDomain] : []),
                ...profiles.flatMap((profile) =>
                  profile.draft.scope.kind === "domain"
                    ? [profile.draft.scope.name]
                    : [],
                ),
              ]),
            ]
              .sort()
              .map((domain) => (
                <option key={domain} value={domain}>
                  {domain}
                </option>
              ))}
          </select>
        </label>
        <div className="row">
          <span className="row-label">
            <span>Start over</span>
            <small>Back to the default style</small>
          </span>
          <span className="row-control">
            <button
              disabled={disabled}
              onClick={() => {
                if (reply)
                  void act({
                    kind: "reset",
                    expected_revision: reply.snapshot.revision,
                  });
              }}
            >
              Reset
            </button>
          </span>
        </div>
      </div>
      {legacy.length > 0 && (
        <section aria-label="Older rules" className="jp-pane">
          <h3 className="section-label">Older rules</h3>
          <ul className="group">
            {legacy.map((rule) => (
              <li key={rule.id} className="row compact">
                <span className="rule-text">{rule.body}</span>
              </li>
            ))}
          </ul>
          <div className="jp-actions">
            <button
              disabled={disabled}
              onClick={() => {
                setDraft(fresh());
                setEditing(null);
                setReview(false);
                setConversion(true);
                setConverted(false);
              }}
            >
              Turn into a profile
            </button>
            {converted && (
              <button
                disabled={disabled}
                onClick={() => {
                  const token = epoch.current;
                  setPending(true);
                  setError("");
                  void onDisableLegacy(legacy.map((rule) => rule.id))
                    .then(() => {
                      if (token === epoch.current) setConverted(false);
                    })
                    .catch((e: unknown) => {
                      if (token === epoch.current) setError(String(e));
                    })
                    .finally(() => {
                      if (token === epoch.current) setPending(false);
                    });
                }}
              >
                Turn off older rules
              </button>
            )}
          </div>
        </section>
      )}
      {draft &&
        (!review ? (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              setReview(true);
            }}
          >
            <h3 className="section-label">
              {editing ? "Edit profile" : "New profile"}
            </h3>
            <div className="group">
              <label className="row">
                <span className="row-label">
                  <span>Name</span>
                </span>
                <input
                  required
                  maxLength={80}
                  value={draft.name}
                  disabled={disabled}
                  aria-label="Profile name"
                  onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                />
              </label>
              <label className="row">
                <span className="row-label">
                  <span>Applies to</span>
                </span>
                <select
                  disabled={disabled}
                  value={draft.scope.kind}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      scope:
                        e.target.value === "domain"
                          ? { kind: "domain", name: "" }
                          : { kind: "personal" },
                    })
                  }
                >
                  <option value="personal">Everything</option>
                  <option value="domain">One area</option>
                </select>
              </label>
              {draft.scope.kind === "domain" && (
                <label className="row">
                  <span className="row-label">
                    <span>Area</span>
                  </span>
                  <input
                    required
                    maxLength={128}
                    disabled={disabled}
                    value={draft.scope.name}
                    onChange={(e) =>
                      setDraft({
                        ...draft,
                        scope: { kind: "domain", name: e.target.value },
                      })
                    }
                  />
                </label>
              )}
              {choiceFields.slice(0, 3).map(choiceRow)}
            </div>
            <details className="editor-more">
              <summary>Tone, format and language</summary>
              <div className="group">
                {choiceFields.slice(3).map(choiceRow)}
              </div>
            </details>
            <div className="jp-actions">
              <button
                type="button"
                className="quiet"
                disabled={pending}
                onClick={() => setDraft(null)}
              >
                Cancel
              </button>
              <button
                className="primary"
                disabled={
                  disabled ||
                  !draft.name.trim() ||
                  roleIsMissing(draft.values, customRoles)
                }
              >
                Review
              </button>
            </div>
          </form>
        ) : (
          <section aria-label="Review profile" className="jp-pane">
            <h3 className="section-label">
              {draft.name}
              <span>
                {draft.scope.kind === "domain"
                  ? draft.scope.name
                  : "Everything"}
              </span>
            </h3>
            <div className="group">
              {choiceFields.map(([key, label]) => (
                <div className="row compact" key={key}>
                  <span className="row-label">
                    <span>{label}</span>
                  </span>
                  <span className="row-value">{show(draft.values, key)}</span>
                </div>
              ))}
            </div>
            <p className="footnote">
              {editing?.draft.enabled
                ? "Applies to your next rewrite."
                : "Saved but off. Press Use to switch to it."}
            </p>
            <div className="jp-actions">
              <button
                className="quiet"
                disabled={pending}
                onClick={() => setReview(false)}
              >
                Edit choices
              </button>
              <button
                className="primary"
                disabled={disabled}
                onClick={() => {
                  if (reply)
                    void act({
                      kind: "save",
                      expected_revision: reply.snapshot.revision,
                      id: editing?.id ?? null,
                      expected_version: editing?.revision ?? null,
                      draft,
                    });
                }}
              >
                Save profile
              </button>
            </div>
          </section>
        ))}
      <h3 className="section-label">
        Profiles
        <button
          type="button"
          className="link"
          disabled={disabled}
          onClick={() => {
            setDraft(fresh());
            setEditing(null);
            setReview(false);
            setConversion(false);
          }}
        >
          New profile
        </button>
      </h3>
      <ul className="group">
        {profiles.length === 0 && (
          <li className="row empty-row">
            <span className="row-label">
              <span>No profiles yet</span>
              <small>Save a style you like and switch to it any time.</small>
            </span>
          </li>
        )}
        {profiles.map((profile) => (
          <li
            key={profile.id}
            className="row wrap"
            aria-label={profile.draft.name}
          >
            <span className="row-label">
              <span>{profile.draft.name}</span>
              <small>
                {profile.draft.scope.kind === "domain"
                  ? profile.draft.scope.name
                  : "Everything"}{" "}
                · {human(profile.draft.values.level)} ·{" "}
                {show(profile.draft.values, "perspective")}
              </small>
              {roleIsMissing(profile.draft.values, customRoles) && (
                <small className="status-text caution">
                  Missing role — choose another
                </small>
              )}
            </span>
            <span className="row-control">
              <span
                className={`badge ${profile.draft.enabled ? "positive" : "quiet"}`}
              >
                {profile.draft.enabled ? "In use" : "Off"}
              </span>
              <button
                disabled={disabled || profile.draft.enabled}
                onClick={() => {
                  if (reply)
                    void act({
                      kind: "activate",
                      expected_revision: reply.snapshot.revision,
                      id: profile.id,
                      expected_version: profile.revision,
                    });
                }}
              >
                Use
              </button>
              <button
                className="quiet"
                disabled={disabled || !profile.draft.enabled}
                onClick={() => {
                  if (reply)
                    void act({
                      kind: "save",
                      expected_revision: reply.snapshot.revision,
                      id: profile.id,
                      expected_version: profile.revision,
                      draft: { ...profile.draft, enabled: false },
                    });
                }}
              >
                Turn off
              </button>
              <button
                className="quiet"
                disabled={disabled}
                onClick={() => {
                  setEditing(profile);
                  setDraft({
                    ...profile.draft,
                    values: { ...profile.draft.values },
                  });
                  setReview(false);
                  setConversion(false);
                }}
              >
                Edit
              </button>
              <button
                className="quiet"
                disabled={disabled || profile.revision < 2}
                title="Go back to the previous version"
                onClick={() => {
                  if (reply)
                    void act({
                      kind: "restore",
                      expected_revision: reply.snapshot.revision,
                      id: profile.id,
                      expected_version: profile.revision,
                      version: profile.revision - 1,
                    });
                }}
              >
                Revert
              </button>
              <button
                className="quiet destructive"
                disabled={disabled}
                onClick={() => {
                  if (reply)
                    void act({
                      kind: "delete",
                      expected_revision: reply.snapshot.revision,
                      id: profile.id,
                      expected_version: profile.revision,
                    });
                }}
              >
                Delete
              </button>
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
