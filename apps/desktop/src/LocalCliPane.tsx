import { useCallback, useEffect, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Icon } from "./Icons";
import type { IconName } from "./Icons";
import { CLAUDE_TERMS_NOTE, CLAUDE_TERMS_URL } from "./providerPolicy";
import {
  PROVIDER_LABELS,
  activeCli,
  activeProvider,
  readyProviders,
  saveDefault,
  savedCli,
  savedDefault,
  selectCli,
  selectProvider,
  type ProviderId,
} from "./providers-default";
import {
  cliNote,
  cliPill,
  cliReady,
  cliSafety,
  onReturn,
  orderCliStatuses,
  SLOW_CLI_NOTE,
  type CliStatus,
} from "./cliProviders";
import {
  OTHER_CLI_SEND_NOTE,
  OWN_CLI_WARNING,
  PANEL_ORDER,
  PROVIDER_BLURBS,
  TEST_SUPPORT,
  USE_FOR_MODES,
  destinationName,
  hotkeyConsent,
  modeUses,
  sendingRule,
  sendsOffMac,
  type ModeUse,
  type PanelProviderId,
} from "./providerPanel";
import { testCliConnection } from "./connectionTest";
import { TestConnection } from "./features/TestConnection";
import { HotkeyConsentCard } from "./HotkeyConsentCard";
import { RouteNotice } from "./features/routeAssign";
import type { Preferences } from "./generated/contracts";

/** The pane key each provider's own settings page is registered under. */
const PANE_KEYS: Record<Exclude<PanelProviderId, "claude">, string> = {
  chatgpt: "ChatGPT",
  anthropic: "Anthropic API key",
  openai: "OpenAI API key",
  openrouter: "OpenRouter",
  local: "Local",
};

const ICONS: Record<PanelProviderId, IconName> = {
  chatgpt: "globe",
  anthropic: "key",
  openai: "key",
  openrouter: "cloud",
  local: "laptop",
  claude: "terminal",
};

interface Row {
  id: PanelProviderId;
  name: string;
  icon: IconName;
  short: string;
  note: string;
  pane?: ReactNode;
}

/**
 * One detected command-line tool: its status, an optional model, Test
 * connection with the measured time, and the button that makes it the rewriter.
 */
/** Model names each tool accepts, offered as picks; any other name can be typed. */
const CLI_MODEL_SUGGESTIONS: Record<string, string[]> = {
  claude: ["sonnet", "opus", "haiku"],
};

function CliCard({
  status,
  active,
  busy,
  error,
  onUse,
  onModel,
}: {
  status: CliStatus;
  active: boolean;
  busy: boolean;
  /** Why the last Use for this tool failed, shown beside its button. */
  error: string;
  onUse: () => void;
  onModel: (model: string) => Promise<void>;
}) {
  const [model, setModel] = useState(status.model ?? "");
  const [modelError, setModelError] = useState("");
  useEffect(() => setModel(status.model ?? ""), [status.model]);
  const commit = () => {
    if (model.trim() === (status.model ?? "")) return;
    setModelError("");
    onModel(model.trim()).catch((failure) => setModelError(String(failure)));
  };
  const note = cliNote(status);
  return (
    <div className="group section" role="group" aria-label={status.name}>
      <div className="row">
        <span className="row-label">
          <span>
            {status.name}
            {status.version && (
              <span className="status-text"> {status.version}</span>
            )}
          </span>
          <small role="status">
            {cliPill(status)}
            {status.slow ? ` · ${SLOW_CLI_NOTE}` : ""}
            {note ? ` · ${note}` : ""}
          </small>
          {status.installed && cliSafety(status) && (
            <small>{cliSafety(status)}</small>
          )}
          {error && (
            <small role="alert" className="composition-error">
              {error}
            </small>
          )}
        </span>
        <span className="row-control">
          {active ? (
            <span className="badge positive">
              <span className="dot" />
              In use
            </span>
          ) : (
            status.installed && (
              <button
                className="primary"
                disabled={busy || !cliReady(status)}
                onClick={onUse}
              >
                {USE_FOR_MODES}
              </button>
            )
          )}
        </span>
      </div>
      {status.installed && status.supportsModel && (
        <label className="row">
          <span className="row-label">
            <span>Model</span>
            <small role={modelError ? "alert" : undefined}>
              {modelError || "Optional. Empty uses the tool’s own default."}
            </small>
          </span>
          <input
            type="text"
            list={
              CLI_MODEL_SUGGESTIONS[status.id]
                ? `cli-models-${status.id}`
                : undefined
            }
            value={model}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            placeholder="default"
            disabled={busy}
            onChange={(e) => setModel(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => {
              if (e.key === "Enter") commit();
            }}
          />
          {CLI_MODEL_SUGGESTIONS[status.id] && (
            <datalist id={`cli-models-${status.id}`}>
              {CLI_MODEL_SUGGESTIONS[status.id].map((name) => (
                <option key={name} value={name} />
              ))}
            </datalist>
          )}
        </label>
      )}
      {status.installed && (
        <TestConnection
          run={() => testCliConnection(status.name, status.id)}
          disabled={busy}
          scope={`own-cli-${status.id}-${status.model ?? ""}`}
          hint={TEST_SUPPORT.claude.note}
        />
      )}
    </div>
  );
}

function modeBadge(use: ModeUse) {
  switch (use.state) {
    case "no_model_needed":
      return <span className="status-text">On-device speech</span>;
    case "ready":
      return <span className="badge positive">Ready</span>;
    case "needs_consent":
      return <span className="status-text">Needs permission</span>;
    case "needs_provider":
      return <span className="status-text">Connect a model</span>;
  }
}

/** Which model each hotkey uses, so nothing about routing is a guess. */
function HotkeyUse({
  active,
  consented,
  cli,
}: {
  active: PanelProviderId | null;
  consented: boolean;
  cli: { name: string; canAllowHotkeys: boolean } | null;
}) {
  return (
    <section className="section" aria-labelledby="hotkey-use">
      <h2 className="section-label" id="hotkey-use">
        What each hotkey uses
      </h2>
      <ul className="group" role="list">
        {modeUses(active, consented, cli).map((use) => (
          <li key={use.mode} className="row">
            <span className="row-label">
              <span>{use.mode}</span>
              <small>{use.uses}</small>
            </span>
            <span className="row-control">{modeBadge(use)}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function ProvidersOverview({
  busy,
  panes = {},
  preferences = null,
  onSave,
}: {
  busy: boolean;
  panes?: Record<string, ReactNode>;
  preferences?: Preferences | null;
  onSave?: (patch: Partial<Preferences>) => Promise<void>;
}) {
  const [clis, setClis] = useState<CliStatus[] | null>(null);
  const [activeId, setActiveId] = useState<ProviderId | null>(null);
  const [activeCliId, setActiveCliId] = useState<string | null>(null);
  const [cliError, setCliError] = useState<{
    id: string;
    message: string;
  } | null>(null);
  const [error, setError] = useState("");
  const [ready, setReady] = useState<Record<ProviderId, boolean> | null>(null);
  const [choice, setChoice] = useState<ProviderId | "">(savedDefault() ?? "");
  const [switching, setSwitching] = useState(false);
  const [checking, setChecking] = useState(false);
  const [open, setOpen] = useState<PanelProviderId | null>(null);

  /** Which route and tool are in use, and which providers are ready. */
  const refreshRoute = useCallback(() => {
    void activeProvider().then(setActiveId);
    void activeCli().then((id) => setActiveCliId(id ?? savedCli()));
    void readyProviders().then(setReady);
  }, []);
  const refresh = useCallback(() => {
    setError("");
    invoke<CliStatus[]>("local_cli_ipc", { action: "status" })
      .then(setClis)
      .catch((failure) => setError(String(failure)));
    refreshRoute();
  }, [refreshRoute]);
  // Re-read on every page change and whenever the window comes back; the tools
  // change in Terminal, not here. Native status answers from a short cache.
  useEffect(refresh, [open, refresh]);
  useEffect(() => onReturn(refresh), [refresh]);
  /** Probes every tool again, past the native cache. */
  const recheck = () => {
    setChecking(true);
    setError("");
    invoke<CliStatus[]>("local_cli_ipc", { action: "recheck" })
      .then(setClis)
      .catch((failure) => setError(String(failure)))
      .finally(() => setChecking(false));
    refreshRoute();
  };

  const choose = (id: ProviderId | "") => {
    setChoice(id);
    if (!id) {
      saveDefault(null);
      return;
    }
    setSwitching(true);
    setError("");
    selectProvider(id)
      .then(() => saveDefault(id))
      .catch((failure) => {
        setError(String(failure));
        setChoice(savedDefault() ?? "");
      })
      .finally(() => {
        setSwitching(false);
        refresh();
      });
  };
  const chooseCli = (id: string) => {
    setSwitching(true);
    setError("");
    setCliError(null);
    selectCli(id)
      .then(() => {
        saveDefault("claude");
        // Claude Code starts a warm process after selection; show it once it
        // is ready rather than polling.
        if (id === "claude")
          void invoke<boolean>("local_cli_ipc", {
            action: "await_warm",
            provider: id,
          })
            .then((ready) => ready && refresh())
            .catch(() => undefined);
      })
      .catch((failure) => setCliError({ id, message: String(failure) }))
      .finally(() => {
        setSwitching(false);
        refresh();
      });
  };
  const setCliModel = async (id: string, model: string) => {
    await invoke("local_cli_ipc", { action: "set_model", provider: id, model });
    refresh();
  };
  const readyIds = PANEL_ORDER.filter((id) => ready?.[id]);
  const activeCliStatus = clis?.find((item) => item.id === activeCliId);

  // One source of truth: the native route if known, else the saved default.
  const current: ProviderId | "" = activeId ?? choice;
  const currentPanel: PanelProviderId | null = current || null;
  // Each installed tool has its own saved hotkey permission; see OTHER_CLI_SEND_NOTE.
  const consent = hotkeyConsent(
    currentPanel,
    (preferences?.auto_send ?? {}) as Partial<Record<string, boolean>>,
    activeCliId,
  );
  const setConsent = async (allowed: boolean) => {
    const key = consent.key;
    if (!key || !preferences || !onSave) return;
    await onSave({ auto_send: { ...preferences.auto_send, [key]: allowed } });
  };

  const rows: Row[] = PANEL_ORDER.map((id) => ({
    id,
    name: PROVIDER_BLURBS[id].name,
    icon: ICONS[id],
    short: PROVIDER_BLURBS[id].short,
    note: PROVIDER_BLURBS[id].note,
    pane: id === "claude" ? undefined : panes[PANE_KEYS[id]],
  }));
  const normalRows = rows.filter((row) => row.id !== "claude");
  const cliRow = rows.find((row) => row.id === "claude")!;
  const opened = rows.find((row) => row.id === open) ?? null;
  const status = (row: Row) =>
    row.id === activeId ? (
      <span className="badge positive">
        <span className="dot" />
        In use
      </span>
    ) : ready?.[row.id] ? (
      <span className="status-text">Ready</span>
    ) : (
      <span className="status-text">Set up</span>
    );

  if (opened) {
    const isCli = opened.id === "claude";
    const showConsent =
      opened.id === currentPanel &&
      sendsOffMac(opened.id) &&
      !!preferences &&
      consent.required;
    return (
      <div
        className="subpage"
        onKeyDown={(e) => {
          if (e.key === "Escape") setOpen(null);
        }}
      >
        <button
          type="button"
          className="back-button quiet"
          autoFocus
          onClick={() => setOpen(null)}
        >
          <Icon name="back" size={14} stroke={2} />
          All providers
        </button>
        <RouteNotice onChanged={refresh} />
        <div className="group section">
          <div className="row with-icon subpage-head" title={opened.note}>
            <span className="row-icon">
              <Icon name={opened.icon} size={20} />
            </span>
            <span className="row-label">
              <span>{opened.name}</span>
              <small>{opened.short}</small>
            </span>
            <span className="row-control">{status(opened)}</span>
          </div>
        </div>
        {isCli &&
          (clis === null ? (
            <p className="footnote" role="status">
              Looking for command-line tools…
            </p>
          ) : (
            orderCliStatuses(clis).map((cli) => (
              <CliCard
                key={cli.id}
                status={cli}
                active={cli.id === activeCliId && opened.id === activeId}
                busy={busy || switching}
                error={cliError?.id === cli.id ? cliError.message : ""}
                onUse={() => chooseCli(cli.id)}
                onModel={(model) => setCliModel(cli.id, model)}
              />
            ))
          ))}
        {isCli && clis !== null && (
          <div className="actions section">
            <button
              type="button"
              disabled={busy || switching || checking}
              onClick={recheck}
            >
              {checking ? "Checking…" : "Check again"}
            </button>
          </div>
        )}
        {error && (
          <p className="footnote" role="alert">
            {error}
          </p>
        )}
        {showConsent && (
          <HotkeyConsentCard
            id={opened.id}
            granted={consent.granted}
            busy={busy || !consent.key}
            onChange={setConsent}
          />
        )}
        {isCli ? (
          <>
            <p className="footnote" role="note">
              {OWN_CLI_WARNING}
            </p>
            <p className="footnote">{OTHER_CLI_SEND_NOTE}</p>
            <p className="footnote">
              {CLAUDE_TERMS_NOTE}{" "}
              <a href={CLAUDE_TERMS_URL} target="_blank" rel="noreferrer">
                Anthropic&rsquo;s page
              </a>
            </p>
          </>
        ) : (
          <div className="subpage-body">{opened.pane}</div>
        )}
        {!isCli && !TEST_SUPPORT[opened.id].tested && (
          <p className="footnote">{TEST_SUPPORT[opened.id].note}</p>
        )}
      </div>
    );
  }
  const listRow = (row: Row) => (
    <li key={row.id}>
      <button
        type="button"
        className="row row-button with-icon drill"
        title={row.note}
        onClick={() => setOpen(row.id)}
      >
        <span className="row-icon">
          <Icon name={row.icon} />
        </span>
        <span className="row-label">
          <span>{row.name}</span>
          <small>{row.short}</small>
        </span>
        <span className="row-control">
          {status(row)}
          <Icon name="chevron" size={12} stroke={2} />
        </span>
      </button>
    </li>
  );
  return (
    <>
      <RouteNotice onChanged={refresh} />
      <HotkeyUse
        active={currentPanel}
        consented={consent.granted}
        cli={
          activeCliStatus
            ? {
                name: activeCliStatus.name,
                canAllowHotkeys: true,
              }
            : null
        }
      />
      {consent.required && currentPanel && (
        <HotkeyConsentCard
          id={currentPanel}
          granted={consent.granted}
          busy={busy || !preferences || !consent.key}
          onChange={setConsent}
        />
      )}
      <section className="section" aria-labelledby="rewrite-with">
        <div className="group">
          <label className="row">
            <span className="row-label">
              <span id="rewrite-with">Rewrite with</span>
            </span>
            <select
              value={current}
              disabled={busy || switching || !ready}
              onChange={(e) => choose(e.target.value as ProviderId | "")}
            >
              {!current && <option value="">Choose…</option>}
              {readyIds.map((id) => (
                <option key={id} value={id}>
                  {PROVIDER_BLURBS[id].name}
                </option>
              ))}
              {current && !ready?.[current] && (
                <option value={current} disabled>
                  {PROVIDER_LABELS[current]}
                </option>
              )}
            </select>
          </label>
        </div>
        <p className="footnote">
          Prompt and Command use this one model.{" "}
          {currentPanel && !sendsOffMac(currentPanel)
            ? "It runs on this Mac, so nothing is sent."
            : sendingRule(
                currentPanel
                  ? destinationName(currentPanel)
                  : "the model you connect",
              )}
        </p>
        {error && (
          <p className="footnote" role="alert">
            {error}
          </p>
        )}
      </section>
      <section className="section" aria-labelledby="providers-list">
        <h2 className="section-label" id="providers-list">
          Connect a model
        </h2>
        <ul className="group" role="list">
          {normalRows.map(listRow)}
        </ul>
      </section>
      <section className="section" aria-labelledby="own-cli-list">
        <h2 className="section-label" id="own-cli-list">
          Command-line tool
        </h2>
        <ul className="group" role="list">
          {listRow(cliRow)}
        </ul>
        <p className="footnote" role="note">
          Runs a tool you installed, with its own login. Off the hotkeys until
          you allow it.
        </p>
        <details className="inline-more section-more">
          <summary>More</summary>
          <p>{OWN_CLI_WARNING}</p>
        </details>
      </section>
      <AboutSubscriptions />
    </>
  );
}

/** Where a subscription can and cannot be used, per each vendor's public terms. */
function AboutSubscriptions() {
  return (
    <details className="section about-subscriptions">
      <summary>About subscriptions</summary>
      <ul>
        <li>
          ChatGPT: “Sign in with ChatGPT” can use your plan if OpenAI has
          approved Jargon for plan usage. That approval is not confirmed.
        </li>
        <li>
          Claude: Anthropic does not let other apps offer Claude sign-in or use
          a Pro or Max login. Use an Anthropic API key, or OpenRouter. Jargon
          does not read or borrow any Claude login. The installed CLI under
          “Command-line tool” is the only way a Claude plan is used, and it runs
          outside Jargon&rsquo;s control.
        </li>
        <li>
          Codex, Gemini, Grok, Cursor, GitHub Copilot, Qwen, Kimi and others: if
          you already use their command-line tool, the installed tool under
          “Command-line tool” runs with its own login, which may fall outside
          that vendor’s terms for third-party apps.
        </li>
        <li>
          OpenAI, Anthropic and OpenRouter: these bill your API account for each
          use. OpenRouter can create its key through your browser.
        </li>
      </ul>
    </details>
  );
}
