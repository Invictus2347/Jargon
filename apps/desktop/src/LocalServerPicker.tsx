import { useCallback, useEffect, useRef, useState } from "react";
import type { LocalEndpointSnapshot } from "./compositionTypes";
import type { DiscoveredServer, LocalRuntime } from "./compositionIpc";
import type { ConnectionTestResult } from "./connectionTest";
import { TestConnection } from "./features/TestConnection";
import { TEST_SUPPORT } from "./providerPanel";
import {
  lookedNote,
  noModelsNote,
  startLabel,
  stoppedNote,
} from "./localServers";
import { InUseBadge } from "./ModelRowParts";
import "./Composition.css";
import "./ModelRows.css";

export type LocalServer = DiscoveredServer;
interface LocalServerPickerProps {
  snapshot: LocalEndpointSnapshot | null;
  busy?: boolean;
  /** Asks servers on this Mac which models they offer. Called when this block is shown or asked again. */
  discover: (origin?: string) => Promise<LocalServer[]>;
  /** Starts an installed app. Only ever called from the button the user pressed. */
  start: (runtime: LocalRuntime) => Promise<void>;
  onUse: (server: LocalServer, model: string) => Promise<void>;
  onDisconnect: () => Promise<void>;
  /** One tiny real request to the connected model. */
  test: () => Promise<ConnectionTestResult>;
}

const host = (origin: string) => origin.replace(/^https?:\/\//, "");
/** How long after a click Start waits for the server to answer, and how often it asks. */
const START_WAIT_MS = 20000;
const START_POLL_MS = 1000;

/** The exact command that gets a small, fast model, ready to copy. Never run by Jargon. */
function PullGuide({ server }: { server: LocalServer }) {
  const [copied, setCopied] = useState(false);
  if (!server.pullCommand) return null;
  return (
    <div className="group">
      <div className="row">
        <span className="row-label">
          <span>Get a small, fast model</span>
          <small>
            {server.recommended} is about 2 GB and answers in a second or two.
            Run this in Terminal, then check again:
          </small>
          <code className="pull-command">{server.pullCommand}</code>
        </span>
        <span className="row-control">
          <button
            type="button"
            onClick={() => {
              void navigator.clipboard
                ?.writeText(server.pullCommand ?? "")
                .then(() => setCopied(true))
                .catch(() => setCopied(false));
            }}
          >
            {copied ? "Copied" : "Copy command"}
          </button>
        </span>
      </div>
    </div>
  );
}

/** Why choosing a server's model failed, in words that say what to do next. */
function whyNotUsed(error: unknown, server: string, model: string): string {
  const code = String(error);
  // A sentence the app wrote itself says more than a generic line would.
  if (/^[A-Z][^:]*[.!?]$/.test(code)) return code;
  if (/Timeout/.test(code))
    return `${server} took too long to answer. It may still be loading ${model}; wait a moment and try again.`;
  if (/ModelChanged/.test(code))
    return `${server} no longer lists ${model}. Check again and pick a model it shows.`;
  if (/Busy/.test(code))
    return "Jargon is still busy with another model. Wait a few seconds and try again.";
  return `Could not use ${model}. Make sure ${server} is still running.`;
}

/** One block: look for Ollama and LM Studio when shown, start one, pick a model, done. */
export function LocalServerPicker(props: LocalServerPickerProps) {
  const [servers, setServers] = useState<LocalServer[] | null>(null);
  const [looking, setLooking] = useState(false);
  const [working, setWorking] = useState<string | null>(null);
  const [starting, setStarting] = useState<LocalRuntime | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [address, setAddress] = useState("");
  const disabled = props.busy || looking || working !== null;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const connected =
    props.snapshot?.probe && props.snapshot.profile?.protocol === "openai"
      ? props.snapshot.profile
      : null;

  const look = useCallback(
    async (origin?: string) => {
      setLooking(true);
      setFailure(null);
      try {
        const found = await props.discover(origin);
        if (mounted.current) setServers(found);
      } catch (error) {
        if (!mounted.current) return;
        setServers([]);
        setFailure(
          typeof error === "string" && error
            ? error
            : "Could not check for servers.",
        );
      } finally {
        if (mounted.current) setLooking(false);
      }
    },
    [props],
  );
  // Providers > Local looks as soon as it is shown. Only loopback addresses are asked.
  const first = useRef(true);
  useEffect(() => {
    if (!first.current) return;
    first.current = false;
    void look();
  }, [look]);

  async function startRuntime(server: LocalServer) {
    if (!server.runtime) return;
    const runtime = server.runtime;
    setStarting(runtime);
    setFailure(null);
    try {
      await props.start(runtime);
      // The app takes a moment to listen; ask until it answers.
      const until = Date.now() + START_WAIT_MS;
      for (;;) {
        const found = await props.discover();
        if (!mounted.current) return;
        setServers(found);
        if (found.some((s) => s.runtime === runtime && s.state === "running"))
          break;
        if (Date.now() >= until) {
          setFailure(
            `${server.name} did not start. Open it yourself and check again.`,
          );
          break;
        }
        await new Promise((done) => setTimeout(done, START_POLL_MS));
      }
    } catch (error) {
      if (mounted.current)
        setFailure(
          typeof error === "string" && error
            ? error
            : `Could not start ${server.name}.`,
        );
    } finally {
      if (mounted.current) setStarting(null);
    }
  }
  async function use(server: LocalServer, model: string) {
    setWorking(`${server.origin} ${model}`);
    setFailure(null);
    try {
      await props.onUse(server, model);
    } catch (error) {
      setFailure(whyNotUsed(error, server.name, model));
    } finally {
      setWorking(null);
    }
  }

  // The connected model gets its own row only when no listed row shows it.
  const listed = servers?.some(
    (server) =>
      server.origin === connected?.origin &&
      server.models.some((m) => m.id === connected.model),
  );
  const disconnect = (
    <button
      className="quiet"
      disabled={disabled}
      onClick={() => {
        setFailure(null);
        void props.onDisconnect().catch(() => {
          setFailure("Could not disconnect.");
        });
      }}
    >
      Disconnect
    </button>
  );
  return (
    <section className="pane" aria-label="Ollama and LM Studio">
      <details className="row-disclosure section local-server" open>
        <summary>
          Use a model from Ollama or LM Studio
          {connected && (
            <span className="summary-meta">In use: {connected.model}</span>
          )}
        </summary>
        <div className="disclosure-body">
          {connected && (
            <div className="group">
              {!listed && (
                <div className="row model-row" data-state="active">
                  <span className="row-label">
                    <span className="model-name">{connected.model}</span>
                    <small>{host(connected.origin)}</small>
                  </span>
                  <span className="row-control">
                    <InUseBadge />
                    {disconnect}
                  </span>
                </div>
              )}
              <TestConnection
                run={props.test}
                disabled={Boolean(props.busy) || working !== null}
                scope={`${connected.origin} ${connected.model}`}
                hint={TEST_SUPPORT.local.note}
              />
            </div>
          )}
          {servers
            ?.filter((server) => server.state !== "not_installed")
            .map((server) => (
              <div key={server.origin}>
                <h4 className="section-label">{server.name}</h4>
                {server.state === "stopped" ? (
                  <div className="group">
                    <div className="row">
                      <span className="row-label">
                        <small role="status">{stoppedNote(server)}</small>
                      </span>
                      {server.canStart && server.runtime && (
                        <span className="row-control">
                          <button
                            type="button"
                            disabled={disabled || starting !== null}
                            onClick={() => void startRuntime(server)}
                          >
                            {startLabel(server, starting === server.runtime)}
                          </button>
                        </span>
                      )}
                    </div>
                  </div>
                ) : server.models.length === 0 ? (
                  <>
                    <p className="footnote">{noModelsNote(server)}</p>
                    <PullGuide server={server} />
                  </>
                ) : (
                  <ul className="group model-list" role="list">
                    {server.models.map((model) => {
                      const inUse =
                        connected?.origin === server.origin &&
                        connected.model === model.id;
                      const key = `${server.origin} ${model.id}`;
                      return (
                        <li
                          key={model.id}
                          className="row model-row"
                          data-state={
                            working === key
                              ? "working"
                              : inUse
                                ? "active"
                                : "idle"
                          }
                          aria-label={model.id}
                        >
                          <span className="row-label">
                            <span className="model-name">{model.id}</span>
                          </span>
                          <span className="row-control model-action">
                            {inUse ? (
                              <>
                                <InUseBadge />
                                {disconnect}
                              </>
                            ) : (
                              <button
                                disabled={disabled}
                                onClick={() => void use(server, model.id)}
                              >
                                {working === key ? "Connecting…" : "Use"}
                              </button>
                            )}
                          </span>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>
            ))}
          <p className="footnote" role="status" aria-live="polite">
            {looking ? "Looking…" : servers ? lookedNote(servers) : ""}
          </p>
          <form
            className="group"
            onSubmit={(event) => {
              event.preventDefault();
              if (address.trim() && !disabled) void look(address.trim());
            }}
          >
            <label className="row">
              <span className="row-label">
                <span>Other address</span>
                <small>For a server on a different port</small>
              </span>
              <input
                className="pane-field"
                type="url"
                maxLength={256}
                value={address}
                disabled={disabled}
                onChange={(event) => setAddress(event.target.value)}
                placeholder="http://127.0.0.1:8000"
              />
            </label>
            <div className="row pane-actions">
              <span className="row-label" />
              <span className="row-control">
                <button
                  type="button"
                  disabled={disabled}
                  onClick={() => void look()}
                >
                  Check again
                </button>
                <button type="submit" disabled={disabled || !address.trim()}>
                  Check this address
                </button>
              </span>
            </div>
          </form>
          {failure && (
            <p className="composition-error" role="alert">
              {failure}
            </p>
          )}
        </div>
      </details>
    </section>
  );
}
