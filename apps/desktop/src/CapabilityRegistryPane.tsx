import { setVisibleInterval } from "./visibleInterval";
import { useCallback, useEffect, useRef, useState } from "react";
import type {
  CapabilityKind,
  DestinationAdapter,
  GrammarKind,
  RegistryCommand,
  RegistryView,
} from "./generated/contracts";
import { registryCommand } from "./ipc";
import "./JargonPanes.css";

export function CapabilityRegistryPane({
  visible,
  privacyEpoch,
}: {
  visible: boolean;
  privacyEpoch: number;
}) {
  const [view, setView] = useState<RegistryView | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [expired, setExpired] = useState(false);
  const generation = useRef(0);
  const request = useRef(0);
  const working = useRef(false);
  const current = useRef({ visible, privacyEpoch });
  current.current = { visible, privacyEpoch };
  const [setup, setSetup] = useState({
    adapter: "codex_project_skills" as DestinationAdapter,
    label: "",
    app_version: "",
    account_scope: "",
  });
  const [manual, setManual] = useState({
    kind: "skill" as CapabilityKind,
    name: "",
    description: "",
    grammar: "unknown" as GrammarKind,
    token: "",
    documentation: "",
    risk: "",
    permissions: "",
  });
  const [argumentsList, setArguments] = useState<
    { name: string; required: boolean; description: string }[]
  >([]);
  const refresh = useCallback(async () => {
    if (!current.current.visible || working.current) return;
    const token = generation.current,
      ordinal = ++request.current;
    try {
      const next = await registryCommand({ kind: "get" });
      if (
        token === generation.current &&
        ordinal === request.current &&
        current.current.visible
      ) {
        setView((old) => (old && old.epoch > next.epoch ? old : next));
      }
    } catch (failure) {
      if (token === generation.current && ordinal === request.current)
        setError(String(failure));
    }
  }, []);
  useEffect(() => {
    generation.current += 1;
    request.current += 1;
    setView(null);
    setError("");
    setBusy(false);
    working.current = false;
    // Reopening is explicit, including after a privacy purge.
    setSetup({
      adapter: "codex_project_skills",
      label: "",
      app_version: "",
      account_scope: "",
    });
    setManual({
      kind: "skill",
      name: "",
      description: "",
      grammar: "unknown",
      token: "",
      documentation: "",
      risk: "",
      permissions: "",
    });
    setArguments([]);
    if (!visible) return;
    const timer = setVisibleInterval(() => void refresh(), 1000);
    const focus = () => void refresh();
    window.addEventListener("focus", focus);
    return () => {
      generation.current += 1;
      request.current += 1;
      timer();
      window.removeEventListener("focus", focus);
      void registryCommand({ kind: "close" }).catch(() => {});
    };
  }, [visible, privacyEpoch, refresh]);
  useEffect(() => {
    setExpired(false);
    if (!view?.active) return;
    const timer = window.setTimeout(() => {
      setExpired(true);
      void refresh();
    }, view.fresh_for_seconds * 1000);
    return () => window.clearTimeout(timer);
  }, [view, refresh]);
  async function act(command: RegistryCommand) {
    const token = generation.current,
      ordinal = ++request.current;
    working.current = true;
    setBusy(true);
    setError("");
    // A changed destination or cancellation hides all old scope content immediately.
    if (
      [
        "activate",
        "refresh",
        "close",
        "cancel",
        "remove_destination",
        "set_discovery",
        "set_personal_discovery",
      ].includes(command.kind)
    )
      setView(null);
    try {
      const next = await registryCommand(command);
      if (
        token === generation.current &&
        ordinal === request.current &&
        current.current.visible
      )
        setView(next);
    } catch (failure) {
      if (token === generation.current && ordinal === request.current) {
        setError(String(failure));
        void refresh();
      }
    } finally {
      if (token === generation.current && ordinal === request.current) {
        working.current = false;
        setBusy(false);
      }
    }
  }
  const active = view?.destinations.find(
    (d) => d.scope.destination_id === view.active?.destination_id,
  );
  if (!visible) return null;
  return (
    <section className="jp-pane" aria-label="Apps and projects">
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {view?.notice && (
        <p role="status" className="footnote">
          {view.notice}
        </p>
      )}
      {!view || view.suspended ? (
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>Apps and projects</span>
              <small>Skills and commands Jargon can mention</small>
            </span>
            <span className="row-control">
              <button
                disabled={busy}
                onClick={() => void act({ kind: "open" })}
              >
                Open
              </button>
            </span>
          </div>
        </div>
      ) : (
        <>
          <ul className="group">
            {view.destinations.length === 0 && (
              <li className="row empty-row">
                <span className="row-label">
                  <span>Nothing added yet</span>
                </span>
              </li>
            )}
            {view.destinations.map((d) => (
              <li className="row wrap" key={d.scope.destination_id}>
                <span className="row-label">
                  <span>{d.label}</span>
                  <small>
                    {d.project_label} · {d.scope.account_scope}
                  </small>
                </span>
                <span className="row-control">
                  <button
                    disabled={busy}
                    onClick={() =>
                      void act({
                        kind: "activate",
                        destination_id: d.scope.destination_id,
                      })
                    }
                  >
                    {active?.scope.destination_id === d.scope.destination_id
                      ? "Reload"
                      : "Open"}
                  </button>
                  <button
                    className="quiet destructive"
                    disabled={busy}
                    title="Remove"
                    onClick={() =>
                      void act({
                        kind: "remove_destination",
                        destination_id: d.scope.destination_id,
                        expected_revision: d.revision,
                      })
                    }
                  >
                    Remove
                  </button>
                </span>
              </li>
            ))}
          </ul>
          {active && (
            <div className="group">
              <label className="row wrap">
                <span className="row-label">
                  <span>Personal skill names</span>
                  <small>
                    Opt in to local ~/.agents/skills name and description
                    metadata for this destination. No links, recursion, bodies,
                    assets or scripts. Up to 512 entries, 16 KiB per header, two
                    seconds per scan. Choose one skill before including its
                    metadata in a reviewed prompt.
                  </small>
                </span>
                <input
                  type="checkbox"
                  aria-label="Personal skill metadata"
                  disabled={busy}
                  checked={active.personal_discovery_enabled}
                  onChange={(e) =>
                    void act({
                      kind: "set_personal_discovery",
                      destination_id: active.scope.destination_id,
                      expected_revision: active.revision,
                      enabled: e.target.checked,
                    })
                  }
                />
              </label>
            </div>
          )}
          <details className="editor-more">
            <summary>Add an app or project</summary>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                void act({ kind: "add_destination", setup });
              }}
            >
              <div className="group">
                <label className="row">
                  <span className="row-label">
                    <span>Type</span>
                  </span>
                  <select
                    value={setup.adapter}
                    disabled={busy}
                    aria-label="Type"
                    onChange={(e) =>
                      setSetup({
                        ...setup,
                        adapter: e.target.value as DestinationAdapter,
                      })
                    }
                  >
                    <option value="codex_project_skills">Codex project</option>
                    <option value="manual">Something else</option>
                  </select>
                </label>
                <label className="row">
                  <span className="row-label">
                    <span>Name</span>
                  </span>
                  <input
                    required
                    maxLength={128}
                    value={setup.label}
                    disabled={busy}
                    onChange={(e) =>
                      setSetup({ ...setup, label: e.target.value })
                    }
                  />
                </label>
                <label className="row">
                  <span className="row-label">
                    <span>Version</span>
                  </span>
                  <input
                    required
                    maxLength={128}
                    value={setup.app_version}
                    disabled={busy}
                    aria-label="App version"
                    onChange={(e) =>
                      setSetup({ ...setup, app_version: e.target.value })
                    }
                  />
                </label>
                <label className="row">
                  <span className="row-label">
                    <span>Account</span>
                  </span>
                  <input
                    required
                    maxLength={128}
                    placeholder="A name, never a password"
                    value={setup.account_scope}
                    disabled={busy}
                    onChange={(e) =>
                      setSetup({ ...setup, account_scope: e.target.value })
                    }
                  />
                </label>
              </div>
              <div className="jp-actions">
                <button className="primary" disabled={busy} type="submit">
                  Choose a folder and add…
                </button>
              </div>
            </form>
          </details>
          {active && (
            <>
              <h3 className="section-label">
                {active.label}
                <span>
                  {active.project_label} · {active.scope.account_scope}
                </span>
              </h3>
              <div className="group">
                <div className="row">
                  <span className="row-label">
                    <span>Tools</span>
                    <small>
                      {expired || view.fresh_for_seconds === 0
                        ? "Out of date"
                        : `${view.rows.length} found`}
                    </small>
                  </span>
                  <span className="row-control">
                    <button
                      disabled={busy}
                      onClick={() =>
                        void act({
                          kind: "refresh",
                          destination_id: active.scope.destination_id,
                        })
                      }
                    >
                      Refresh
                    </button>
                  </span>
                </div>
                {active.scope.adapter === "codex_project_skills" && (
                  <label className="row">
                    <span className="row-label">
                      <span>Find skills automatically</span>
                      <small>Reads names and descriptions only</small>
                    </span>
                    <input
                      type="checkbox"
                      checked={active.discovery_enabled}
                      disabled={busy}
                      onChange={(e) =>
                        void act({
                          kind: "set_discovery",
                          destination_id: active.scope.destination_id,
                          expected_revision: active.revision,
                          enabled: e.target.checked,
                        })
                      }
                    />
                  </label>
                )}
                <div className="row">
                  <span className="row-label">
                    <span>From a file</span>
                    <small>Add tools listed in a file</small>
                  </span>
                  <span className="row-control">
                    <button
                      disabled={busy}
                      onClick={() =>
                        void act({
                          kind: "preview_manifest",
                          destination_id: active.scope.destination_id,
                        })
                      }
                    >
                      Choose file…
                    </button>
                  </span>
                </div>
              </div>
              <details className="editor-more">
                <summary>Details for file authors</summary>
                <div className="group">
                  <pre tabIndex={0}>
                    {JSON.stringify(active.scope, null, 2)}
                  </pre>
                </div>
              </details>
              <details className="editor-more">
                <summary>Add a tool by hand</summary>
                <form
                  onSubmit={(event) => {
                    event.preventDefault();
                    void act({
                      kind: "preview_manual",
                      destination_id: active.scope.destination_id,
                      capability: {
                        kind: manual.kind,
                        name: manual.name,
                        description: manual.description,
                        arguments: argumentsList,
                        grammar: {
                          kind: manual.grammar,
                          reported_token:
                            manual.grammar === "unknown" ? null : manual.token,
                          documentation: manual.documentation || null,
                        },
                        risk_note: manual.risk,
                        permission_notes: manual.permissions
                          .split("\n")
                          .filter((x) => x.trim()),
                      },
                    });
                  }}
                >
                  <div className="group">
                    <label className="row">
                      <span className="row-label">
                        <span>Type</span>
                      </span>
                      <select
                        value={manual.kind}
                        disabled={busy}
                        onChange={(e) =>
                          setManual({
                            ...manual,
                            kind: e.target.value as CapabilityKind,
                          })
                        }
                      >
                        {["skill", "plugin", "command", "resource"].map(
                          (kind) => (
                            <option key={kind}>{kind}</option>
                          ),
                        )}
                      </select>
                    </label>
                    <label className="row">
                      <span className="row-label">
                        <span>Name</span>
                      </span>
                      <input
                        required
                        maxLength={128}
                        value={manual.name}
                        disabled={busy}
                        onChange={(e) =>
                          setManual({ ...manual, name: e.target.value })
                        }
                      />
                    </label>
                    <label className="row">
                      <span className="row-label">
                        <span>How it is called</span>
                      </span>
                      <select
                        value={manual.grammar}
                        disabled={busy}
                        onChange={(e) =>
                          setManual({
                            ...manual,
                            grammar: e.target.value as GrammarKind,
                          })
                        }
                      >
                        <option value="unknown">Not sure</option>
                        <option value="reported_text_token">
                          A text keyword
                        </option>
                        <option value="reported_structured_mention">
                          An @-mention
                        </option>
                      </select>
                    </label>
                    {manual.grammar !== "unknown" && (
                      <label className="row">
                        <span className="row-label">
                          <span>Keyword</span>
                        </span>
                        <input
                          required
                          maxLength={128}
                          value={manual.token}
                          disabled={busy}
                          onChange={(e) =>
                            setManual({ ...manual, token: e.target.value })
                          }
                        />
                      </label>
                    )}
                    <label className="row">
                      <span className="row-label">
                        <span>Link or note</span>
                        <small>Optional</small>
                      </span>
                      <input
                        maxLength={1024}
                        value={manual.documentation}
                        disabled={busy}
                        aria-label="Link or note"
                        onChange={(e) =>
                          setManual({
                            ...manual,
                            documentation: e.target.value,
                          })
                        }
                      />
                    </label>
                    <label className="row stack">
                      <span className="row-label">
                        <span>Description</span>
                      </span>
                      <textarea
                        required
                        maxLength={1024}
                        value={manual.description}
                        disabled={busy}
                        onChange={(e) =>
                          setManual({ ...manual, description: e.target.value })
                        }
                      />
                    </label>
                    <label className="row stack">
                      <span className="row-label">
                        <span>Heads-up</span>
                        <small>Optional</small>
                      </span>
                      <textarea
                        maxLength={512}
                        value={manual.risk}
                        disabled={busy}
                        onChange={(e) =>
                          setManual({ ...manual, risk: e.target.value })
                        }
                      />
                    </label>
                    <label className="row stack">
                      <span className="row-label">
                        <span>What it can access</span>
                        <small>One per line</small>
                      </span>
                      <textarea
                        maxLength={4096}
                        value={manual.permissions}
                        disabled={busy}
                        onChange={(e) =>
                          setManual({ ...manual, permissions: e.target.value })
                        }
                      />
                    </label>
                    {argumentsList.map((arg, index) => (
                      <div
                        className="row wrap arg"
                        role="group"
                        aria-label={`Argument ${index + 1}`}
                        key={index}
                      >
                        <input
                          required
                          maxLength={64}
                          placeholder="Name"
                          aria-label={`Argument ${index + 1} name`}
                          value={arg.name}
                          disabled={busy}
                          onChange={(e) =>
                            setArguments(
                              argumentsList.map((a, i) =>
                                i === index
                                  ? { ...a, name: e.target.value }
                                  : a,
                              ),
                            )
                          }
                        />
                        <input
                          maxLength={512}
                          placeholder="Description"
                          aria-label={`Argument ${index + 1} description`}
                          value={arg.description}
                          disabled={busy}
                          onChange={(e) =>
                            setArguments(
                              argumentsList.map((a, i) =>
                                i === index
                                  ? { ...a, description: e.target.value }
                                  : a,
                              ),
                            )
                          }
                        />
                        <label className="row-control">
                          <input
                            type="checkbox"
                            checked={arg.required}
                            disabled={busy}
                            onChange={(e) =>
                              setArguments(
                                argumentsList.map((a, i) =>
                                  i === index
                                    ? { ...a, required: e.target.checked }
                                    : a,
                                ),
                              )
                            }
                          />
                          Required
                        </label>
                        <button
                          type="button"
                          className="quiet destructive"
                          disabled={busy}
                          onClick={() =>
                            setArguments(
                              argumentsList.filter((_, i) => i !== index),
                            )
                          }
                        >
                          Remove
                        </button>
                      </div>
                    ))}
                  </div>
                  <div className="jp-actions">
                    <button
                      type="button"
                      className="quiet"
                      disabled={busy || argumentsList.length >= 16}
                      onClick={() =>
                        setArguments([
                          ...argumentsList,
                          { name: "", description: "", required: false },
                        ])
                      }
                    >
                      Add argument
                    </button>
                    <button className="primary" type="submit" disabled={busy}>
                      Review
                    </button>
                  </div>
                </form>
              </details>
              {expired || view.fresh_for_seconds === 0 ? (
                <p role="status" className="status-text caution">
                  Out of date. Refresh to continue.
                </p>
              ) : view.rows.length === 0 ? (
                <p className="footnote">No tools here yet.</p>
              ) : (
                <ul className="group">
                  {view.rows.map((row) => (
                    <li key={row.descriptor.id}>
                      <div className="row">
                        <span className="row-label">
                          <span>{row.descriptor.name}</span>
                          <small>{row.descriptor.description}</small>
                        </span>
                        <span className="row-control">
                          <button
                            className="quiet destructive"
                            disabled={busy}
                            onClick={() =>
                              void act({
                                kind: "remove_capability",
                                destination_id: active.scope.destination_id,
                                capability_id: row.descriptor.id,
                                expected_revision: row.descriptor.revision,
                              })
                            }
                          >
                            Remove
                          </button>
                        </span>
                      </div>
                      <details className="row-more">
                        <summary>Details</summary>
                        <span className="chips">
                          {(
                            [
                              "discovered",
                              "installed",
                              "authenticated",
                              "callable",
                              "preparation",
                            ] as const
                          ).map((fact) => (
                            <span
                              key={fact}
                              className="badge quiet"
                              title={
                                row.availability[fact].checked_unix_ms != null
                                  ? `Checked ${new Date(row.availability[fact].checked_unix_ms).toLocaleString()}`
                                  : undefined
                              }
                            >
                              {fact} · {row.availability[fact].state}
                            </span>
                          ))}
                        </span>
                        <p className="row-sub">{row.availability.reason}</p>
                        <p className="row-sub">
                          Found by {row.descriptor.provenance.method} ·{" "}
                          {row.descriptor.provenance.source_key}
                        </p>
                      </details>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
          {view.preview && (
            <section aria-label="Review capability import" className="jp-pane">
              <h3 className="section-label">
                Review {view.preview.additions.length} tools
              </h3>
              <ul className="group">
                {view.preview.additions.map((d) => (
                  <li key={d.id}>
                    <div className="row">
                      <span className="row-label">
                        <span>{d.name}</span>
                        <small>{d.description}</small>
                      </span>
                      <span className="badge quiet">{d.kind}</span>
                    </div>
                    <div className="row-detail">
                      <p className="row-sub">
                        {d.grammar.reported_token ?? "No keyword"}
                      </p>
                      {d.risk_note && <p className="row-sub">{d.risk_note}</p>}
                      {d.permission_notes.length > 0 && (
                        <ul className="row-sub">
                          {d.permission_notes.map((note, i) => (
                            <li key={i}>{note}</li>
                          ))}
                        </ul>
                      )}
                    </div>
                  </li>
                ))}
              </ul>
              <div className="jp-actions">
                <button
                  className="quiet"
                  onClick={() => void act({ kind: "cancel" })}
                >
                  Discard
                </button>
                <button
                  className="primary"
                  disabled={busy}
                  onClick={() =>
                    void act({ kind: "apply", token: view.preview!.token })
                  }
                >
                  Save
                </button>
              </div>
            </section>
          )}
          <div className="jp-actions">
            <button
              className="quiet"
              disabled={busy}
              onClick={() => void act({ kind: "close" })}
            >
              Close
            </button>
          </div>
        </>
      )}
      {busy && (
        <div className="jp-actions">
          <button onClick={() => void act({ kind: "cancel" })}>Stop</button>
        </div>
      )}
    </section>
  );
}
