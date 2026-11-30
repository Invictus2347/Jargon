import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AnthropicPane } from "./AnthropicPane";
import { BundledPane, useRewriteAvailability } from "./BundledPane";
import type { Preferences } from "./generated/contracts";
import { FirstRunConsent } from "./FirstRunConsent";
import { ChatgptPane } from "./ChatgptPane";
import { ModalDialog } from "./ModalDialog";
import { DirectApiPane } from "./DirectApiPane";
import {
  readyProviders,
  savedCli,
  saveDefault,
  savedDefault,
  selectProvider,
  type ProviderId,
} from "./providers-default";
import {
  choiceState,
  cliToFix,
  detectedTool,
  downloadSize,
  orderedChoices,
  recommendedChoice,
  toolName,
  type CliProbe,
  type Persona,
  type ProviderChoice,
} from "./firstRunLogic";
import { onReturn } from "./cliProviders";
import { Glyph, type IconName } from "./FirstRunParts";
import { RewritePreview } from "./FirstRunDemo";
import { OWN_TOOL_NAME } from "./providerPanel";

const CHOICES: Record<
  ProviderChoice,
  { name: string; mark: string; setup: string }
> = {
  // Descriptive, and a plain terminal mark: no Claude Code name or logo as a
  // Jargon feature (Anthropic legal-and-compliance page).
  claude: { name: OWN_TOOL_NAME, mark: ">_", setup: "" },
  chatgpt: { name: "ChatGPT", mark: "chat", setup: "Continue with ChatGPT" },
  apikey: { name: "API key", mark: "key", setup: "OpenAI or Anthropic" },
  local: {
    name: "On this Mac",
    mark: "laptop",
    setup: "Private, works offline",
  },
};
const GLYPHS = new Set(["chat", "key", "laptop"]);

/** Which saved provider ids satisfy a tile. */
const PROVIDERS: Record<ProviderChoice, ProviderId[]> = {
  claude: ["claude"],
  chatgpt: ["chatgpt"],
  apikey: ["anthropic", "openai", "openrouter"],
  local: ["local"],
};

type Ready = Record<ProviderId, boolean>;

export function useReadyProviders(poll: boolean) {
  const [ready, setReady] = useState<Ready | null>(null);
  const refresh = useCallback(async () => {
    const next = await readyProviders();
    setReady(next);
    return next;
  }, []);
  useEffect(() => {
    void refresh();
    if (!poll) return;
    const timer = window.setInterval(() => void refresh(), 1500);
    return () => window.clearInterval(timer);
  }, [poll, refresh]);
  return { ready, refresh };
}

/** The tile whose provider is the saved default and still usable. */
function connectedChoice(ready: Ready | null): ProviderChoice | null {
  const saved = savedDefault();
  if (!saved || !ready?.[saved]) return null;
  return (
    (Object.keys(PROVIDERS) as ProviderChoice[]).find((choice) =>
      PROVIDERS[choice].includes(saved),
    ) ?? null
  );
}

export function RewriteStep({
  onNext,
  persona,
  preferences,
  onSavePreferences,
}: {
  onNext: () => void;
  persona: Persona | null;
  /** Saved preferences, for the hotkey-sending question after connecting. */
  preferences?: Preferences | null;
  onSavePreferences?: (patch: Partial<Preferences>) => Promise<void> | void;
}) {
  const [clis, setClis] = useState<CliProbe[] | null>(null);
  const [sheet, setSheet] = useState<ProviderChoice | null>(null);
  const [hint, setHint] = useState<ProviderChoice | null>(null);
  const [keyTab, setKeyTab] = useState<"openai" | "anthropic">("anthropic");
  const [error, setError] = useState("");
  const [connected, setConnected] = useState<ProviderChoice | null>(null);
  // A setup sheet is watched so it closes once its provider works; the CLI
  // tiles change in Terminal, so they are re-read when the window comes back.
  const { ready, refresh } = useReadyProviders(sheet !== null);
  const bundled = useRewriteAvailability();
  const localReady =
    !!ready?.local ||
    !!bundled?.snapshot.models.some((m) => m.installed && m.verified);
  const rewriteModel =
    bundled?.catalog.find((m) => m.recommended) ?? bundled?.catalog[0];

  /** `recheck` probes the tools again instead of reading the native cache. */
  const probe = useCallback((recheck = false) => {
    void invoke<CliProbe[]>("local_cli_ipc", {
      action: recheck ? "recheck" : "status",
    })
      .then(setClis)
      .catch(() => setClis([]));
  }, []);
  useEffect(() => {
    probe();
    return onReturn(() => {
      probe();
      void refresh();
    });
  }, [probe, refresh]);
  useEffect(() => {
    if (!connected) setConnected(connectedChoice(ready));
  }, [ready, connected]);

  const chooseProvider = useCallback(
    async (choice: ProviderChoice, latest: Ready) => {
      const id = PROVIDERS[choice].find((item) => latest[item]);
      if (!id) return false;
      try {
        await selectProvider(id);
        saveDefault(id);
        setConnected(choice);
        setSheet(null);
        setError("");
        return true;
      } catch (reason) {
        setError(reason instanceof Error ? reason.message : String(reason));
        return false;
      }
    },
    [],
  );

  // A sheet closes by itself the moment its provider becomes usable.
  useEffect(() => {
    if (sheet && ready && PROVIDERS[sheet].some((id) => ready[id]))
      void chooseProvider(sheet, ready);
  }, [sheet, ready, chooseProvider]);

  const tap = async (choice: ProviderChoice) => {
    setError("");
    const state = choiceState(choice, clis);
    if (state === "ready" || state === "untested") {
      await chooseProvider(choice, await refresh());
      return;
    }
    if (state === "setup") {
      // Already usable (a signed-in ChatGPT, a downloaded model): one tap.
      const latest = await refresh();
      if (PROVIDERS[choice].some((id) => latest[id])) {
        await chooseProvider(choice, latest);
        return;
      }
      setSheet(choice);
      return;
    }
    setHint(choice);
    probe(true);
  };

  // The "your own tool" tile is named for the tool found on this Mac.
  const tool = detectedTool(clis);
  const connectedTool =
    clis?.find((cli) => cli.installed && cli.id === savedCli()) ?? tool;
  const nameOf = (choice: ProviderChoice) =>
    choice === "claude" && (connected === "claude" ? connectedTool : tool)
      ? toolName((connected === "claude" ? connectedTool : tool) as CliProbe)
      : CHOICES[choice].name;
  const recommended = recommendedChoice({ clis, localReady });
  const choices = [
    recommended,
    ...orderedChoices(clis).filter((choice) => choice !== recommended),
  ];
  const subtitle = (choice: ProviderChoice, state: string) =>
    state === "ready"
      ? "Ready · one tap"
      : state === "untested"
        ? "Found on this Mac · tap to try it"
        : state === "broken"
          ? "Found, but it did not run"
          : state === "missing"
            ? "Not installed"
            : choice === "local"
              ? localReady
                ? "Private, offline · Ready"
                : rewriteModel
                  ? `Private, offline · ${downloadSize(rewriteModel.downloadBytes)} download`
                  : CHOICES.local.setup
              : CHOICES[choice].setup;

  return (
    <>
      <h1 id="fr-title">
        {connected
          ? `${nameOf(connected)} is connected`
          : "Connect a text model"}
      </h1>
      <p className="fr-lede">
        {connected
          ? "Prompt and Command will use it."
          : "Dictation works without one. Prompt and Command need it."}
      </p>
      <RewritePreview
        persona={persona}
        connected={!!connected}
        via={
          connected
            ? nameOf(connected)
            : choiceState("claude", clis) === "ready"
              ? nameOf("claude")
              : null
        }
      />
      <div className="fr-tiles" role="group" aria-label="Ways to connect">
        {choices.map((choice, i) => {
          const state = choiceState(choice, clis);
          const info = CHOICES[choice];
          const on = connected === choice;
          return (
            <button
              key={choice}
              className="fr-tile"
              data-state={on ? "connected" : state}
              style={{ animationDelay: `${i * 40}ms` }}
              aria-pressed={on}
              onClick={() => void tap(choice)}
            >
              <span
                className="fr-tile-mark"
                data-choice={choice}
                aria-hidden="true"
              >
                {GLYPHS.has(info.mark) ? (
                  <Glyph name={info.mark as IconName} />
                ) : (
                  info.mark
                )}
              </span>
              <span className="fr-tile-text">
                <strong>{nameOf(choice)}</strong>
                <small>{on ? "Connected" : subtitle(choice, state)}</small>
              </span>
              {on ? (
                <span className="fr-tile-badge" aria-hidden="true">
                  ✓
                </span>
              ) : choice === recommended ? (
                <span className="fr-tile-flag">Recommended</span>
              ) : null}
            </button>
          );
        })}
      </div>
      {hint && choiceState(hint, clis) !== "ready" && (
        <p className="fr-hint" role="status">
          {(() => {
            const fix = cliToFix(clis);
            return fix ? (
              <>
                Run <code>{fix.login}</code> in Terminal to set up {fix.name},
                then tap again.
              </>
            ) : (
              <>
                Install a command-line AI tool yourself, such as Claude Code or
                Codex, sign in to it once, then tap again.
              </>
            );
          })()}
        </p>
      )}
      {error && (
        <p role="alert" className="fr-error">
          {error}
        </p>
      )}
      {connected && (
        <FirstRunConsent
          key={connected}
          preferences={preferences}
          onSave={onSavePreferences}
          toolName={connected === "claude" ? nameOf("claude") : undefined}
        />
      )}
      <div className="fr-actions">
        <button
          className={connected ? "fr-cta" : "fr-quiet"}
          data-preview-next
          onClick={onNext}
        >
          {connected ? "Continue" : "Skip for now"}
        </button>
      </div>
      {sheet && (
        <div className="fr-sheet-scrim" onClick={() => setSheet(null)}>
          <ModalDialog
            className="fr-sheet"
            label={CHOICES[sheet].name}
            onEscape={() => setSheet(null)}
          >
            <header>
              <strong>{CHOICES[sheet].name}</strong>
              <button
                className="fr-close"
                aria-label="Close"
                onClick={() => setSheet(null)}
              >
                ×
              </button>
            </header>
            {sheet === "apikey" && (
              <div
                className="fr-segment"
                role="tablist"
                aria-label="API key provider"
                onKeyDown={(event) => {
                  // WAI-ARIA tabs: arrows move between tabs and select them.
                  if (
                    !["ArrowLeft", "ArrowRight", "Home", "End"].includes(
                      event.key,
                    )
                  )
                    return;
                  event.preventDefault();
                  const next =
                    event.key === "Home"
                      ? "anthropic"
                      : event.key === "End"
                        ? "openai"
                        : keyTab === "anthropic"
                          ? "openai"
                          : "anthropic";
                  setKeyTab(next);
                  event.currentTarget
                    .querySelector<HTMLElement>(`[data-tab="${next}"]`)
                    ?.focus();
                }}
              >
                {(["anthropic", "openai"] as const).map((tab) => (
                  <button
                    key={tab}
                    role="tab"
                    data-tab={tab}
                    aria-selected={keyTab === tab}
                    tabIndex={keyTab === tab ? 0 : -1}
                    onClick={() => setKeyTab(tab)}
                  >
                    {tab === "anthropic" ? "Anthropic" : "OpenAI"}
                  </button>
                ))}
              </div>
            )}
            <div className="fr-sheet-body">
              {sheet === "chatgpt" && (
                <ChatgptPane busy={false} privacyEpoch={0} />
              )}
              {sheet === "apikey" &&
                (keyTab === "anthropic" ? (
                  <AnthropicPane busy={false} privacyEpoch={0} />
                ) : (
                  <DirectApiPane busy={false} />
                ))}
              {sheet === "local" && <BundledPane busy={false} />}
            </div>
          </ModalDialog>
        </div>
      )}
    </>
  );
}
