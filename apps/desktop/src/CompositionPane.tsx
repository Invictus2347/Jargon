import { setVisibleInterval } from "./visibleInterval";
import { useSessionKey } from "./useSessionKey";
import { providerErrorText } from "./providerErrors";
import { sameValue } from "./stable";
import { sessionModeEntry } from "./sessionEntry";
import { Segmented } from "./Segmented";
import { OpenRouterPane } from "./OpenRouterPane";
import { ChatgptPane } from "./ChatgptPane";
import { ProvidersOverview } from "./LocalCliPane";
import { autoSendOptions } from "./providerPolicy";
import { ChatgptPlanStrip } from "./ChatgptPlanStrip";
import { AnthropicPane } from "./AnthropicPane";
import { DirectApiPane } from "./DirectApiPane";
import { BundledPane, useRewriteAvailability } from "./BundledPane";
import { CustomRolesEditor, PromptRoleSelect } from "./CustomRoles";
import { effectiveRole } from "./roleUse";
import { LocalServerPane } from "./LocalServerPane";
import { ProcessingIndicator } from "./motion/ProcessingIndicator";
import { RevisionTransition } from "./motion/RevisionTransition";
import { acceptCompositionSequence } from "./motion/motionState";
import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { CompositionReview } from "./CompositionReview";
import { LocalEndpointSettings } from "./LocalEndpointSettings";
import type { LocalEndpointSnapshot } from "./compositionTypes";
import {
  compositionCommand,
  connectLocal,
  defaultComposeOptions,
} from "./compositionIpc";
import type {
  CompositionView,
  ComposeOptions,
  CompositionCommand,
} from "./compositionIpc";
import { sameOutputSession } from "./insertion-ipc";
import { dictate } from "./dictation-ipc";
import type {
  AutoSend,
  DictationSnapshot,
  Preferences,
  ProfileVersion,
  ResolvedProfile,
} from "./generated/contracts";

function useConnection() {
  const [snapshot, setSnapshot] = useState<LocalEndpointSnapshot | null>(null);
  const accept = useCallback(
    (next: LocalEndpointSnapshot) =>
      setSnapshot((old) =>
        old && (old.generation > next.generation || sameValue(old, next))
          ? old
          : next,
      ),
    [],
  );
  useEffect(() => {
    let disposed = false;
    let release: (() => void) | undefined;
    void listen<LocalEndpointSnapshot>("local-connection-v1", (e) => {
      if (!disposed) accept(e.payload);
    }).then((stop) => {
      if (disposed) stop();
      else release = stop;
    });
    void compositionCommand<LocalEndpointSnapshot>({ kind: "connection" })
      .then((next) => {
        if (!disposed) accept(next);
      })
      .catch(() => {});
    const timer = setVisibleInterval(() => {
      void compositionCommand<LocalEndpointSnapshot>({ kind: "connection" })
        .then((next) => {
          if (!disposed) accept(next);
        })
        .catch(() => {});
    }, 1000);
    return () => {
      disposed = true;
      release?.();
      timer();
    };
  }, [accept]);
  return [snapshot, accept] as const;
}
const AUTO_SEND = autoSendOptions() as [keyof AutoSend, string][];
/** Per-provider opt-in for sending hotkey rewrites without the Send step. */
function AutoSendSettings({
  preferences,
  busy,
  onSave,
}: {
  preferences: Preferences;
  busy: boolean;
  onSave: (patch: Partial<Preferences>) => Promise<void>;
}) {
  return (
    <details className="row-disclosure section">
      <summary>Hotkey sending, provider by provider</summary>
      <p className="small">
        The Prompt and Command hotkeys send your dictated text, and any text you
        chose to include as context, to a provider that is on here as soon as
        you release the shortcut, and the result is pasted where you were
        typing. A provider that is off makes them stop at &ldquo;Waiting for
        your Send&rdquo; in Jargon: nothing is sent or pasted until you press
        Send. API keys bill your account for each rewrite. Local models never
        leave this Mac and need no setting. Your own installed CLI is off until
        you turn it on.
      </p>
      {AUTO_SEND.map(([id, label]) => (
        <label key={id}>
          <input
            type="checkbox"
            checked={preferences.auto_send[id]}
            disabled={busy}
            onChange={(e) =>
              void onSave({
                auto_send: { ...preferences.auto_send, [id]: e.target.checked },
              })
            }
          />
          {label}
        </label>
      ))}
    </details>
  );
}
export function PostprocessingSettings({
  busy,
  privacyEpoch,
  preferences,
  onSave,
}: {
  busy: boolean;
  privacyEpoch: number;
  preferences: Preferences | null;
  onSave: (patch: Partial<Preferences>) => Promise<void>;
}) {
  const [snapshot, accept] = useConnection();
  return (
    <>
      <ProvidersOverview
        busy={busy}
        preferences={preferences}
        onSave={onSave}
        panes={{
          Local: (
            <>
              <BundledPane
                busy={busy}
                details={
                  <LocalEndpointSettings
                    key={snapshot?.profile?.profileId ?? "new"}
                    snapshot={snapshot}
                    busy={busy}
                    onConnect={async (input) =>
                      accept(await connectLocal(input))
                    }
                    onDisconnect={async () =>
                      accept(
                        await compositionCommand<LocalEndpointSnapshot>({
                          kind: "disconnect",
                        }),
                      )
                    }
                    onCancel={async () =>
                      accept(
                        await compositionCommand<LocalEndpointSnapshot>({
                          kind: "disconnect",
                        }),
                      )
                    }
                  />
                }
              />
              <LocalServerPane busy={busy} />
            </>
          ),
          ChatGPT: <ChatgptPane busy={busy} privacyEpoch={privacyEpoch} />,
          "OpenAI API key": <DirectApiPane busy={busy} />,
          "Anthropic API key": (
            <AnthropicPane busy={busy} privacyEpoch={privacyEpoch} />
          ),
          OpenRouter: (
            <OpenRouterPane
              key={`router-${privacyEpoch}`}
              busy={busy}
              privacyEpoch={privacyEpoch}
            />
          ),
        }}
      />
      {preferences && (
        <AutoSendSettings
          preferences={preferences}
          busy={busy}
          onSave={onSave}
        />
      )}
    </>
  );
}
const ENHANCEMENT_NOTE: Record<string, string> = {
  low: "Small corrections. Your wording stays yours.",
  medium: "Clearer structure, same meaning.",
  high: "Fuller rewrite with suggested approaches. The on-device model runs this as Medium.",
};
export function ComposeControls({
  preferences,
  profiles,
  busy,
  roleNote,
  onSave,
}: {
  preferences: Preferences | null;
  profiles: ProfileVersion[];
  busy: boolean;
  /** Replaces the role hint when a writing profile overrides the default. */
  roleNote?: string | null;
  onSave: (
    patch: Partial<Preferences>,
    propagateFailure?: boolean,
  ) => Promise<void>;
}) {
  const level = preferences?.enhancement_level ?? "low";
  const styleSelect = (
    key: "tone" | "text_format" | "text_length",
    label: string,
    values: string[],
  ) => (
    <label className="row">
      <span className="row-label">
        <span>{label}</span>
      </span>
      <select
        value={preferences?.[key] ?? "preserve"}
        disabled={busy}
        onChange={(e) => void onSave({ [key]: e.target.value })}
      >
        {values.map((v) => (
          <option key={v} value={v}>
            {v === "preserve" ? "Keep mine" : v[0].toUpperCase() + v.slice(1)}
          </option>
        ))}
      </select>
    </label>
  );
  return (
    <>
      <section className="section" aria-labelledby="writing-heading">
        <h2 className="section-label" id="writing-heading">
          Prompt roles
        </h2>
        <div className="group">
          <div className="row">
            <span className="row-label">
              <span>Enhancement</span>
              <small>{ENHANCEMENT_NOTE[level]}</small>
            </span>
            <Segmented
              label="Enhancement"
              value={level}
              disabled={busy}
              onChange={(enhancement_level) =>
                void onSave({ enhancement_level })
              }
              options={[
                { value: "low", label: "Low" },
                { value: "medium", label: "Medium" },
                { value: "high", label: "High" },
              ]}
            />
          </div>
          <label className="row">
            <span className="row-label">
              <span>Prompt role</span>
              <small>
                {roleNote ??
                  "Who the Prompt key writes as. Pick one, or add your own under Your roles below."}
              </small>
            </span>
            <PromptRoleSelect
              preferences={preferences}
              busy={busy}
              onSave={onSave}
            />
          </label>
          <div className="row">
            <span className="row-label">
              <span>Command and rewrites are for</span>
              <small>
                Who reads the result: people, or another AI. Applies to Command
                and to rewrites you start in this window. The Prompt key always
                writes an AI prompt, and the Dictation key never rewrites.
              </small>
            </span>
            <Segmented
              label="Output intent"
              value={preferences?.output_intent ?? "fluent_writing"}
              disabled={busy}
              onChange={(output_intent) => void onSave({ output_intent })}
              options={[
                { value: "fluent_writing", label: "People" },
                {
                  value: "prompt",
                  label: "AI prompts",
                  title: "Shape the result as a prompt for another model",
                },
              ]}
            />
          </div>
        </div>
      </section>
      <CustomRolesEditor
        preferences={preferences}
        profiles={profiles}
        busy={busy}
        onSave={onSave}
      />
      <details className="row-disclosure section">
        <summary>
          Default style
          <span className="summary-meta" style={{ marginLeft: "auto" }}>
            Tone, format, length
          </span>
        </summary>
        <div>
          {styleSelect("tone", "Tone", [
            "preserve",
            "neutral",
            "warm",
            "direct",
            "formal",
          ])}
          {styleSelect("text_format", "Format", [
            "preserve",
            "paragraphs",
            "bullets",
            "numbered",
          ])}
          {styleSelect("text_length", "Length", [
            "preserve",
            "concise",
            "expanded",
          ])}
          <label className="row">
            <span className="row-label">
              <span>Spelling</span>
            </span>
            <select
              value={preferences?.locale ?? "en-US"}
              disabled={busy}
              onChange={(e) => void onSave({ locale: e.target.value })}
            >
              <option value="en-US">American English</option>
              <option value="en-GB">British English</option>
            </select>
          </label>
        </div>
      </details>
    </>
  );
}
interface Props {
  snapshot: DictationSnapshot;
  preferences: Preferences | null;
  busy: boolean;
  editing: boolean;
  exactPhrase: boolean;
  resolvedProfile: ResolvedProfile | null;
  onSnapshot: (next: DictationSnapshot) => void;
  onEdit: () => void;
}
export function CompositionPane(props: Props) {
  const fixedPromptIntent = sessionModeEntry(props.snapshot) === "prompt";
  const role = effectiveRole(props.preferences, props.resolvedProfile);
  const [selecting, setSelecting] = useState(false);
  const originalRegion = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const update = () => {
      const selection = document.getSelection();
      setSelecting(
        !!selection &&
          !selection.isCollapsed &&
          !!originalRegion.current &&
          (originalRegion.current.contains(selection.anchorNode) ||
            originalRegion.current.contains(selection.focusNode)),
      );
    };
    document.addEventListener("selectionchange", update);
    return () => document.removeEventListener("selectionchange", update);
  }, []);
  const availability = useRewriteAvailability();
  const [view, setView] = useState<CompositionView | null>(null);
  const [options, setOptions] = useState<ComposeOptions>(
    props.preferences
      ? {
          use_profile_style: true,
          intent: props.preferences.output_intent,
          tone: props.preferences.tone,
          format: props.preferences.text_format,
          length: props.preferences.text_length,
          locale: props.preferences.locale,
        }
      : defaultComposeOptions,
  );
  const optionsEdited = useRef(false);
  const changeOptions = (next: ComposeOptions) => {
    optionsEdited.current = true;
    setOptions({ ...next, use_profile_style: false });
  };
  useEffect(() => {
    const preferences = props.preferences;
    if (preferences && !optionsEdited.current)
      setOptions({
        use_profile_style: true,
        intent: preferences.output_intent,
        tone: preferences.tone,
        format: preferences.text_format,
        length: preferences.text_length,
        locale: preferences.locale,
      });
  }, [props.preferences]);
  const [acknowledged, setAcknowledged] = useState(false);
  const [alwaysSend, setAlwaysSend] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const current = useRef(props.snapshot);
  current.current = props.snapshot;
  const accept = useCallback((next: CompositionView | null) => {
    if (next && sameOutputSession(current.current.session, next.session))
      setView((old) =>
        acceptCompositionSequence(old, next, current.current.session),
      );
  }, []);
  const sessionKey = useSessionKey(props.snapshot.session);
  useEffect(() => {
    let disposed = false;
    let release: (() => void) | undefined;
    setView(null);
    setError(null);
    setStopping(false);
    setAcknowledged(false);
    void listen<CompositionView>("composition-status-v1", (e) => {
      if (!disposed) accept(e.payload);
    }).then((stop) => {
      if (disposed) stop();
      else release = stop;
    });
    if (sessionKey)
      void compositionCommand<CompositionView | null>({
        kind: "get",
        session: sessionKey,
      })
        .then((next) => {
          if (!disposed) accept(next);
        })
        .catch(() => {});
    // Recover missed lifecycle events using native snapshots, never predicted progress.
    const timer = setVisibleInterval(() => {
      const session = current.current.session;
      if (session)
        void compositionCommand<CompositionView | null>({
          kind: "get",
          session,
        })
          .then((next) => {
            if (!disposed) accept(next);
          })
          .catch(() => {});
    }, 1000);
    return () => {
      disposed = true;
      timer();
      release?.();
    };
  }, [sessionKey, accept]);
  useEffect(
    () => setAcknowledged(false),
    [view?.review?.receipt.identity.attempt_id],
  );
  const available = availability?.available;
  useEffect(() => {
    if (available === false) setView(null);
  }, [availability?.route, available]);
  const activeView =
    view && sameOutputSession(props.snapshot.session, view.session)
      ? view
      : null;
  const composing = activeView?.phase === "composing";
  const awaitingSend = activeView?.phase === "awaiting_send";
  // Who the request goes to and with which model, exactly as the preview names them.
  const sendTarget = `${activeView?.input?.route ?? "this provider"} (${
    activeView?.remote_preview?.model ??
    activeView?.input?.model ??
    "model unknown"
  })`;
  async function act(
    kind:
      | "compose"
      | "retry"
      | "send"
      | "cancel"
      | "use_result"
      | "copy_result"
      | "keep_original"
      | "choose",
    choiceId?: string,
  ) {
    const session = props.snapshot.session;
    if (!session) return;
    setError(null);
    if (kind === "cancel") setStopping(true);
    if (kind === "compose" || kind === "retry") setStopping(false);
    try {
      let payload: CompositionCommand;
      switch (kind) {
        case "compose":
          payload = {
            kind,
            session,
            options,
            rewrite_expanded_prompt: props.exactPhrase,
          };
          break;
        case "send":
          payload = {
            kind,
            session,
            preview_id: activeView?.remote_preview?.previewId ?? "",
            // A Command send never widens the hotkey-rewrite auto-send opt-in.
            always_send:
              alwaysSend &&
              !!activeView?.auto_deliver &&
              !activeView?.input?.copy_only,
          };
          break;
        case "use_result":
        case "copy_result":
          payload = {
            kind,
            session,
            attempt_id: activeView?.review?.receipt.identity.attempt_id ?? "",
            acknowledged,
          };
          break;
        case "choose":
          payload = { kind, session, choice_id: choiceId ?? "" };
          break;
        default:
          payload = { kind, session };
      }
      const result = await compositionCommand<
        DictationSnapshot | CompositionView | null
      >(payload);
      if (result && "schema_version" in result) props.onSnapshot(result);
      else accept(result);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      throw e;
    }
  }
  if (props.snapshot.phase !== "ready") return null;
  return (
    <section>
      <p role="note" className="footnote">
        Rewriting is experimental. Check names, numbers and meaning before using
        a result.
      </p>
      {activeView?.input?.screenshot && (
        <p className="small" role="note">
          This request includes a screenshot of the window you were in.
        </p>
      )}
      {activeView?.input?.profile && (
        <p>
          Profile: {activeView.input.profile.name} · version{" "}
          {activeView.input.profile.revision} · {activeView.input.profile.id}
        </p>
      )}
      {fixedPromptIntent && (
        <p className="small" role="note">
          Prompt: this recording was rewritten as{" "}
          {role?.label ?? "General prompt engineer"}
          {role?.profileName ? ` (set by profile ${role.profileName})` : ""}.
          Your saved mode and writing intent are unchanged.
        </p>
      )}
      <details>
        <summary>Rewrite options</summary>
        <label>
          <input
            type="checkbox"
            checked={options.use_profile_style}
            disabled={composing || awaitingSend}
            onChange={(e) => {
              optionsEdited.current = true;
              setOptions({ ...options, use_profile_style: e.target.checked });
            }}
          />
          {fixedPromptIntent
            ? "Use active profile style. Prompt intent stays fixed for this recording."
            : "Use active profile style and intent. Changing a control below creates an explicit session override."}
        </label>
        <label>
          Output intent
          <select
            value={fixedPromptIntent ? "prompt" : options.intent}
            disabled={fixedPromptIntent || composing || awaitingSend}
            onChange={(e) =>
              changeOptions({
                ...options,
                intent: e.target.value as ComposeOptions["intent"],
              })
            }
          >
            <option value="fluent_writing">Fluent writing</option>
            <option value="prompt">Prompt for another model</option>
          </select>
        </label>
        <label>
          Tone
          <select
            value={options.tone}
            disabled={composing || awaitingSend}
            onChange={(e) =>
              changeOptions({
                ...options,
                tone: e.target.value as ComposeOptions["tone"],
              })
            }
          >
            {["preserve", "neutral", "warm", "direct", "formal"].map((v) => (
              <option key={v}>{v}</option>
            ))}
          </select>
        </label>
        <label>
          Format
          <select
            value={options.format}
            disabled={composing || awaitingSend}
            onChange={(e) =>
              changeOptions({
                ...options,
                format: e.target.value as ComposeOptions["format"],
              })
            }
          >
            {["preserve", "paragraphs", "bullets", "numbered"].map((v) => (
              <option key={v}>{v}</option>
            ))}
          </select>
        </label>
        <label>
          Length
          <select
            value={options.length}
            disabled={composing || awaitingSend}
            onChange={(e) =>
              changeOptions({
                ...options,
                length: e.target.value as ComposeOptions["length"],
              })
            }
          >
            {["preserve", "concise", "expanded"].map((v) => (
              <option key={v}>{v}</option>
            ))}
          </select>
        </label>
        <label>
          English locale
          <select
            value={options.locale}
            disabled={composing || awaitingSend}
            onChange={(e) =>
              changeOptions({
                ...options,
                locale: e.target.value,
              })
            }
          >
            <option>en-US</option>
            <option>en-GB</option>
          </select>
        </label>
      </details>
      {awaitingSend && activeView.remote_preview && (
        <section aria-labelledby="direct-preview-heading">
          <h3 id="direct-preview-heading">
            {activeView.remote_preview.metadataOnly
              ? "Review screenshot request details"
              : "Review this exact remote request"}
          </h3>
          <p role="status">
            Awaiting your Send. No provider request has been sent.
          </p>
          <p>
            {activeView.remote_preview.origin} ·{" "}
            {activeView.remote_preview.model}
          </p>
          <p>
            Included: {activeView.remote_preview.includedClasses.join(", ")}.{" "}
            {activeView.remote_preview.wireBytes.toLocaleString()} bytes;{" "}
            {activeView.remote_preview.conservativeInputTokens.toLocaleString()}{" "}
            conservative input tokens and{" "}
            {activeView.remote_preview.reservedOutputTokens} output tokens
            reserved. These bounds are not a price quote.
          </p>
          <p>
            Your selected provider bills your account. Provider retention can
            apply; cancelling cannot recall sent text or images, or undo usage.
          </p>
          <label htmlFor="direct-exact-body">
            {activeView.remote_preview.metadataOnly
              ? "Request metadata — image bytes are omitted; review the image in the screenshot preview"
              : "Exact JSON sent to the provider"}
          </label>
          <textarea
            id="direct-exact-body"
            rows={12}
            readOnly
            value={activeView.remote_preview.exactJson}
          />
          {activeView.auto_deliver && activeView.input?.copy_only && (
            <p className="small">
              After you send, the Command result is copied to the clipboard,
              because Jargon is now in front. Paste it where you need it.
            </p>
          )}
          {activeView.auto_deliver && !activeView.input?.copy_only && (
            <>
              <p className="small">
                This hotkey rewrite is waiting here because automatic sending is
                off for {sendTarget}. Nothing has been sent. After you send, the
                rewrite is pasted into the app you dictated in if it is in
                front, otherwise copied, and this draft closes.
              </p>
              <label>
                <input
                  type="checkbox"
                  checked={alwaysSend}
                  onChange={(e) => setAlwaysSend(e.target.checked)}
                />
                Always send hotkey rewrites to {sendTarget} without asking. You
                can turn this off in Providers.
              </label>
            </>
          )}
          <button
            disabled={props.busy || props.editing}
            onClick={() => void act("send").catch(() => {})}
          >
            {activeView.auto_deliver
              ? `Send to ${sendTarget} and use the rewrite`
              : `Send to ${sendTarget} and review rewrite`}
          </button>
          <button onClick={() => void act("cancel").catch(() => {})}>
            Cancel prepared request
          </button>
        </section>
      )}
      <ChatgptPlanStrip
        remoteErrorCode={activeView?.remote_error?.code}
        refreshKey={`${props.snapshot.original?.length ?? 0}:${activeView?.sequence ?? 0}`}
      />
      {activeView?.remote_error && (
        <p role="alert">
          {providerErrorText(activeView.remote_error.code)}
          {activeView.remote_error.requestMayHaveBeenReceived
            ? " The provider may have received this text."
            : " No provider receipt is indicated for this failure."}
          {activeView.remote_error.usageMayHaveBeenCharged &&
            " API usage may have been charged."}{" "}
          No automatic retry was sent.
        </p>
      )}
      <CompositionReview
        original={props.snapshot.original ?? ""}
        activityStatusProvided={composing}
        originalContent={
          <div ref={originalRegion}>
            <ProcessingIndicator
              snapshot={props.snapshot}
              composition={activeView}
              visible={!props.editing}
              editing={props.editing}
              effectsEnabled={!stopping && !error}
              selecting={selecting}
              frozen={
                activeView?.input
                  ? {
                      session: activeView.session,
                      sequence: activeView.sequence,
                      ...activeView.input,
                    }
                  : null
              }
            >
              <pre>{props.snapshot.original ?? ""}</pre>
            </ProcessingIndicator>
          </div>
        }
        resultContent={
          <RevisionTransition
            snapshot={props.snapshot}
            composition={activeView}
            baseline={
              activeView?.input?.baseline ?? props.snapshot.original ?? ""
            }
            visible={!props.editing}
            editing={props.editing}
          />
        }
        review={activeView?.review ?? null}
        busy={composing}
        error={error ?? activeView?.error}
        canCompose={
          !!availability?.available &&
          !props.busy &&
          !props.editing &&
          !awaitingSend
        }
        onCompose={() => act("compose")}
        onRetry={() => act("retry")}
        onRecompose={() => act("compose")}
        onCancel={() => act("cancel")}
        onEdit={async () => {
          await act("cancel");
          props.onEdit();
        }}
        onCopyOriginal={async () => {
          if (props.snapshot.session)
            props.onSnapshot(
              await dictate({
                kind: "copy_original",
                session: props.snapshot.session,
              }),
            );
        }}
        onCopyResult={() => act("copy_result")}
        onKeepOriginal={() => act("keep_original")}
        onChoose={(choice_id) => act("choose", choice_id)}
      />
      {!!activeView?.review?.receipt.material_flags.length && (
        <label>
          <input
            type="checkbox"
            checked={acknowledged}
            onChange={(e) => setAcknowledged(e.target.checked)}
          />
          I reviewed the flagged changes against my Original.
        </label>
      )}
      {activeView?.review?.final_text != null &&
        !activeView.input?.copy_only && (
          <button
            disabled={
              props.busy ||
              props.editing ||
              composing ||
              (!!activeView.review.receipt.material_flags.length &&
                !acknowledged)
            }
            onClick={() => {
              void act("use_result").catch(() => {});
            }}
          >
            Use reviewed result as draft
          </button>
        )}
      {props.exactPhrase && !activeView && (
        <p className="small">
          Compose explicitly rewrites this expanded code phrase. Its saved
          wording remains unchanged.
        </p>
      )}
      {!availability?.available && (
        <p className="small">
          To use Rewrite, connect a provider in Providers or download a local
          rewriting model in Models.
        </p>
      )}
    </section>
  );
}
