import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import type {
  DictationSnapshot,
  Preferences,
  ShortcutBehavior,
} from "./generated/contracts";
import { FirstRunConsent } from "./FirstRunConsent";
import type { ModelProgress, SpeechState } from "./dictation-ipc";
import type { ShellStatus } from "./shellIpc";
import type { SetupPermissions } from "./FirstRun";
import { recommendedSpeech } from "./FirstRun";
import {
  FIRST_RUN_STEPS,
  accessibilityRecovery,
  clearProgress,
  saveAttempt,
  saveStep,
  savedAttempt,
  savedStep,
  savePersona,
  savedStat,
  type Persona,
  savedPersona,
  type FirstRunStep,
} from "./firstRunLogic";
import {
  BeforeAfter,
  RewriteDemo,
  SaidBubble,
  TranscriptCard,
  landingFor,
} from "./FirstRunDemo";
import { RewriteStep } from "./FirstRunRewrite";
import { ModeSummary } from "./ModeSummary";
import { holdVerb, type ModeShortcuts } from "./modes";
import { formatShortcut, shortcutParts, spokenShortcut } from "./shortcut";
import { Keycaps, ShortcutRecorder } from "./ShortcutRecorder";
import { PracticeStep } from "./FirstRunPractice";
import {
  KeyPressDemo,
  ProgressRing,
  StepIcon,
  Confetti,
  TypingPreview,
  Wordmark,
  reducedMotion,
} from "./FirstRunParts";
import "./FirstRun.css";

type FirstRunProps = {
  permissions: SetupPermissions | null;
  speech: SpeechState | null;
  shell: ShellStatus | null;
  /** The saved Prompt and Command shortcuts (Dictation comes from `shell`). */
  extraShortcuts?: { prompt: string | null; command: string | null };
  behavior: ShortcutBehavior | null;
  /** Saved preferences, for the hotkey-sending permission on the last step. */
  preferences?: Preferences | null;
  onSavePreferences?: (patch: Partial<Preferences>) => Promise<void> | void;
  /** Command has a model, screen reading on and sharing approved. */
  commandReady?: boolean;
  snapshot: DictationSnapshot | null;
  progress: ModelProgress | null;
  modelBusy: boolean;
  busy: boolean;
  error: string;
  onRequest: (kind: "microphone" | "accessibility") => Promise<void>;
  onModel: (kind: string, id?: string) => Promise<void>;
  onStart: () => void;
  onStop: () => void;
  onDismiss: () => void;
  onShortcut: (accelerator: string) => Promise<void>;
  /** `openCommand` lands on the Command screen-access section in Settings. */
  onFinish: (openCommand?: boolean) => void;
  onLeave: (page?: "Models") => void;
};

const store = (() => {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
})();
const ADVANCE_MS = 900;
const MB = (bytes: number) => Math.round(bytes / 1e6);

export function FirstRun(props: FirstRunProps) {
  const [step, setStep] = useState(() => savedStep(store));
  const [dir, setDir] = useState<"forward" | "back">("forward");
  const [sendPending, setSendPending] = useState(false);
  const [persona, setPersona] = useState(() => savedPersona(store));
  const stageRef = useRef<HTMLElement>(null);
  const ghostRef = useRef<HTMLDivElement>(null);
  const goTo = (next: number) => {
    const bounded = Math.min(Math.max(next, 0), FIRST_RUN_STEPS.length - 1);
    setDir(bounded >= step ? "forward" : "back");
    crossfade(stageRef.current, ghostRef.current, bounded >= step);
    setStep(bounded);
    saveStep(store, bounded);
  };
  const go = (id: FirstRunStep) => goTo(FIRST_RUN_STEPS.indexOf(id));
  // The step the user pressed Next/Back in is replaced, so move focus to the
  // new step (its heading names it) instead of dropping it on the page body.
  const firstStep = useRef(true);
  useEffect(() => {
    if (firstStep.current) {
      firstStep.current = false;
      return;
    }
    stageRef.current?.focus({ preventScroll: true });
  }, [step]);
  const next = () => goTo(step + 1);
  const current = FIRST_RUN_STEPS[step];
  const stat = current === "ready" ? savedStat(store) : null;

  const model = recommendedSpeech(props.speech);
  const row = props.speech?.status.models.find((m) => m.id === model?.id);
  const selected = !!model && props.speech?.status.selectedModelId === model.id;
  const modelReady = !!row?.installed && selected;
  const downloading =
    !!props.speech?.status.operation &&
    props.speech.status.operation.modelId === model?.id;
  const progress =
    props.progress?.modelId === model?.id ? props.progress : null;
  const fraction =
    progress && progress.totalBytes > 0
      ? progress.completedBytes / progress.totalBytes
      : 0;
  const micOn = props.permissions?.microphone === "granted";
  // The download chip lingers as "ready" and fades instead of vanishing.
  const [chipDone, setChipDone] = useState(false);
  const wasDownloading = useRef(false);
  useEffect(() => {
    if (wasDownloading.current && !downloading) {
      setChipDone(true);
      const timer = window.setTimeout(() => setChipDone(false), 1200);
      wasDownloading.current = false;
      return () => window.clearTimeout(timer);
    }
    wasDownloading.current = downloading;
  }, [downloading]);
  const modeKeys: ModeShortcuts = {
    dictation: props.shell?.shortcut,
    prompt: props.extraShortcuts?.prompt,
    command: props.extraShortcuts?.command,
  };
  const finish = (openCommand = false) => {
    if (props.snapshot?.phase === "ready") props.onDismiss();
    clearProgress(store);
    props.onFinish(openCommand);
  };

  return (
    <div className="fr-shell">
      {step >= 1 && (
        <ModelAutopilot
          id={model?.id}
          installed={!!row?.installed}
          selected={selected}
          failed={!!row?.error}
          busy={props.modelBusy || downloading}
          onModel={props.onModel}
        />
      )}
      <main className="fr-main">
        <div className="fr-ghost-layer" ref={ghostRef} aria-hidden="true" />
        <section
          key={step}
          ref={stageRef}
          className="fr-stage"
          data-dir={dir}
          data-step={current}
          aria-labelledby="fr-title"
          tabIndex={-1}
        >
          {current === "hook" && (
            <>
              <Wordmark />
              <h1 id="fr-title" className="fr-display">
                Say it messy.
                <br />
                <span>Send it clear.</span>
              </h1>
              <RewriteDemo
                persona={persona}
                onPersona={(next) => {
                  savePersona(store, next);
                  setPersona(next);
                }}
              />
              <div className="fr-actions">
                <button className="fr-cta" data-preview-next onClick={next}>
                  Get started
                </button>
              </div>
            </>
          )}
          {current === "microphone" && (
            <MicrophoneStep
              persona={persona}
              permissions={props.permissions}
              busy={props.busy}
              onRequest={props.onRequest}
              onNext={next}
            />
          )}
          {current === "model" && (
            <>
              {modelReady ? (
                <TranscriptCard persona={persona} />
              ) : (
                <ProgressRing
                  fraction={fraction}
                  label={`${Math.round(fraction * 100)}%`}
                />
              )}
              <h1 id="fr-title">
                {modelReady
                  ? "Speech model ready"
                  : row?.error
                    ? "The download hit a snag"
                    : "Getting your speech model"}
              </h1>
              <p className="fr-lede">
                {modelReady
                  ? "Transcription now runs on this Mac."
                  : "Downloads once. Then it works offline."}
                {model && (
                  <span
                    className="fr-info"
                    tabIndex={0}
                    role="img"
                    data-tip={`${model.name} · ${MB(model.downloadBytes)} MB`}
                    aria-label={`${model.name}, ${MB(model.downloadBytes)} MB`}
                  >
                    i
                  </span>
                )}
              </p>

              {row?.error && (
                <p role="alert" className="fr-error">
                  {row.error}
                </p>
              )}
              <div className="fr-actions">
                {row?.error && model ? (
                  <button
                    className="fr-cta"
                    onClick={() => void props.onModel("download", model.id)}
                  >
                    Try again
                  </button>
                ) : null}
                <button
                  className={row?.error ? "fr-quiet" : "fr-cta"}
                  data-preview-next
                  onClick={next}
                >
                  {modelReady ? "Continue" : "Keep going"}
                </button>
              </div>
              <button
                className="fr-link"
                onClick={() => props.onLeave("Models")}
              >
                Choose another model
              </button>
            </>
          )}
          {current === "accessibility" && (
            <AccessibilityStep
              persona={persona}
              trusted={!!props.permissions?.accessibility}
              busy={props.busy}
              onRequest={props.onRequest}
              onNext={next}
            />
          )}
          {current === "modes" && (
            <>
              <h1 id="fr-title">Three ways to talk</h1>
              <p className="fr-lede">
                {holdVerb(props.behavior)} a key, talk
                {props.behavior === "toggle" ? ", press it again" : ", let go"}.
                The key picks what Jargon does with your words.
              </p>
              <ModeSummary
                variant="firstrun"
                shortcuts={modeKeys}
                showPillNote={false}
                renderKey={(mode) => (
                  <ModeKey
                    value={modeKeys[mode.id]}
                    label={`${mode.name} shortcut`}
                    onChange={
                      mode.id === "dictation" ? props.onShortcut : undefined
                    }
                    disabled={props.busy}
                    spoken={`${mode.name} shortcut: `}
                  />
                )}
              />
              <div className="fr-actions">
                <button className="fr-cta" data-preview-next onClick={next}>
                  Continue
                </button>
              </div>
            </>
          )}
          {current === "rewrite" && (
            <RewriteStep
              onNext={next}
              persona={persona}
              preferences={props.preferences}
              onSavePreferences={props.onSavePreferences}
            />
          )}
          {current === "practice" && (
            <PracticeStep
              snapshot={props.snapshot}
              persona={persona ?? "prompts"}
              shortcut={props.shell?.shortcut}
              promptShortcut={props.extraShortcuts?.prompt}
              onShortcut={props.onShortcut}
              busy={props.busy}
              canRecord={
                modelReady &&
                micOn &&
                ["idle", "cancelled", "failed"].includes(
                  props.snapshot?.phase ?? "",
                )
              }
              blocker={!modelReady ? "model" : !micOn ? "microphone" : null}
              modelPercent={downloading ? Math.round(fraction * 100) : null}
              onStart={props.onStart}
              onStop={props.onStop}
              onDismiss={props.onDismiss}
              onFix={(what) =>
                go(
                  what === "model"
                    ? "model"
                    : what === "microphone"
                      ? "microphone"
                      : "rewrite",
                )
              }
              onNext={next}
            />
          )}
          {current === "ready" && (
            <>
              {stat && <Confetti />}
              <h1 id="fr-title" className="fr-display">
                {stat ? "That's Jargon." : "You're ready."}
              </h1>
              {stat && (
                <>
                  <div className="fr-closer-row">
                    <span className="fr-streak">
                      <svg
                        viewBox="0 0 24 24"
                        width="20"
                        height="20"
                        aria-hidden="true"
                      >
                        <path d="M12 2.5c1 3.5 5.5 5.5 5.5 11a5.5 5.5 0 01-11 0c0-2.6 1.4-4 2.4-5.2.3 1.7 1.1 2.7 2.1 3.2-.6-3.4.2-6.3 1-9z" />
                      </svg>
                      Day 1 streak
                    </span>
                    <span className="fr-stat">
                      {stat.fillers > 0 && (
                        <>
                          <b>−{stat.fillers}</b> fillers
                          {" · "}
                        </>
                      )}
                      {stat.saved ? (
                        <>
                          <b>{stat.saved}s</b> saved vs typing
                        </>
                      ) : (
                        <>
                          <b>{stat.words}</b>{" "}
                          {stat.best
                            ? "words cleaned up"
                            : "words, zero typing"}
                        </>
                      )}
                    </span>
                  </div>
                  {stat.best && (
                    <BeforeAfter
                      said={stat.best.said}
                      wrote={stat.best.wrote.split("\n")}
                      label="Your best take"
                    />
                  )}
                </>
              )}
              <KeyPressDemo
                shortcut={props.shell?.shortcut}
                held={["arming", "recording"].includes(
                  props.snapshot?.phase ?? "",
                )}
              />
              <p className="fr-lede">
                {props.behavior === "toggle"
                  ? "Press anywhere. Talk. Press again."
                  : "Hold anywhere. Talk. Let go."}
              </p>
              <FirstRunConsent
                skipIfAnswered
                preferences={props.preferences}
                onSave={props.onSavePreferences}
                onPending={setSendPending}
              />
              <ModeSummary
                variant="firstrun"
                shortcuts={modeKeys}
                showNeeds={false}
                showPillNote={false}
                label="Your shortcuts"
                commandSetup={{
                  ready: !!props.commandReady,
                  onOpen: () => finish(true),
                }}
              />
              <CommandTip
                shortcut={props.extraShortcuts?.command}
                behavior={props.behavior}
                ready={!!props.commandReady}
              />
              <div className="fr-actions">
                <button
                  className="fr-cta"
                  data-preview-next
                  onClick={() => finish()}
                >
                  {sendPending ? "Start without it" : "Start using Jargon"}
                </button>
              </div>
            </>
          )}
          {props.error && current !== "practice" && (
            <p role="alert" className="fr-error">
              {props.error}
            </p>
          )}
        </section>
      </main>
      {/* After the step in the DOM, so Tab reaches the step's own controls first
          and then Back and Later; CSS order keeps them drawn at the top. */}
      <header className="fr-top">
        <button
          className="fr-icon-button"
          aria-label="Back"
          disabled={step === 0}
          onClick={() => goTo(step - 1)}
        >
          <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
            <path d="M15 5l-7 7 7 7" />
          </svg>
        </button>
        <div
          className="fr-bar"
          role="progressbar"
          aria-label="Setup progress"
          aria-valuemin={1}
          aria-valuemax={FIRST_RUN_STEPS.length}
          aria-valuenow={step + 1}
        >
          <span
            style={{ width: `${(100 * (step + 1)) / FIRST_RUN_STEPS.length}%` }}
          />
        </div>
        <span className="sr-only" aria-live="polite">
          Step {step + 1} of {FIRST_RUN_STEPS.length}
        </span>
        {current === "ready" ? (
          <span className="fr-later" aria-hidden="true" />
        ) : (
          <button
            type="button"
            className="fr-quiet fr-later"
            onClick={() => props.onLeave()}
          >
            Finish later
          </button>
        )}
      </header>
      {(downloading || chipDone) && current !== "model" && (
        <button
          className="fr-chip"
          data-done={!downloading}
          onClick={() => go("model")}
        >
          <span
            className="fr-chip-ring"
            style={{ "--p": downloading ? fraction : 1 } as CSSProperties}
          />
          {downloading
            ? `Speech model · ${Math.round(fraction * 100)}%`
            : "Speech model ready"}
        </button>
      )}
    </div>
  );
}

/**
 * One mode's shortcut as keycaps. With `onChange` (Dictation) a "Change" link
 * swaps the keycaps for the shortcut recorder, already listening, so a simpler
 * key can be picked before the first practice.
 */
function ModeKey(props: {
  value: string | null | undefined;
  label: string;
  spoken: string;
  disabled: boolean;
  onChange?: (accelerator: string) => Promise<void>;
}): ReactNode {
  const [editing, setEditing] = useState(false);
  const host = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (editing)
      host.current
        ?.querySelector<HTMLButtonElement>(".shortcut-field")
        ?.click();
  }, [editing]);
  const caps = props.value ? (
    <span
      role="img"
      aria-label={`${props.spoken}${spokenShortcut(props.value, "mac")}`}
    >
      <Keycaps parts={shortcutParts(props.value, "mac")} />
    </span>
  ) : (
    <span className="mode-unset">Not set</span>
  );
  if (!props.onChange) return caps;
  return (
    <span className="fr-keycell" ref={host}>
      {editing ? (
        <>
          <ShortcutRecorder
            label={props.label}
            value={props.value ?? null}
            disabled={props.disabled}
            onChange={async (next) => {
              if (next) await props.onChange?.(next);
              setEditing(false);
            }}
          />
          <button className="fr-link" onClick={() => setEditing(false)}>
            Done
          </button>
        </>
      ) : (
        <>
          {caps}
          <button
            className="fr-link"
            disabled={props.disabled}
            onClick={() => setEditing(true)}
          >
            Change
          </button>
        </>
      )}
    </span>
  );
}

/** A "try it" tip for Command: it has no practice rep, since it needs the screen. */
function CommandTip(props: {
  shortcut: string | null | undefined;
  behavior: ShortcutBehavior | null;
  ready: boolean;
}) {
  const keys = props.shortcut ? formatShortcut(props.shortcut, "mac") : null;
  return (
    <div className="fr-tip" role="note">
      <strong>Try Command when you are set up</strong>
      <p>
        Select some text in any app, {holdVerb(props.behavior).toLowerCase()}
        {keys ? ` ${keys}` : " the Command key"} and say what to do with it,
        like “make this shorter”. Jargon pastes the result in place.
        {props.ready
          ? ""
          : " It needs a text model and screen reading turned on first."}
      </p>
    </div>
  );
}

/** Leaves a non-interactive copy of the outgoing step fading out under the new one. */
function crossfade(
  stage: HTMLElement | null,
  layer: HTMLElement | null,
  forward: boolean,
) {
  if (!stage || !layer || reducedMotion()) return;
  const ghost = stage.cloneNode(true) as HTMLElement;
  ghost
    .querySelectorAll("[id], [data-preview-next], [data-preview-busy]")
    .forEach((el) => {
      el.removeAttribute("id");
      el.removeAttribute("data-preview-next");
      el.removeAttribute("data-preview-busy");
    });
  ghost.removeAttribute("aria-labelledby");
  ghost.classList.add("fr-ghost");
  ghost.dataset.dir = forward ? "forward" : "back";
  ghost.inert = true;
  layer.replaceChildren(ghost);
  window.setTimeout(() => ghost.remove(), 200);
}

/** Starts the recommended download on arrival and selects it once installed. */
function ModelAutopilot(props: {
  id: string | undefined;
  installed: boolean;
  selected: boolean;
  failed: boolean;
  busy: boolean;
  onModel: (kind: string, id?: string) => Promise<void>;
}) {
  const started = useRef<string | null>(null);
  const { id, installed, selected, failed, busy, onModel } = props;
  useEffect(() => {
    if (!id || busy || failed) return;
    if (!installed && started.current !== `download:${id}`) {
      started.current = `download:${id}`;
      void onModel("download", id);
    } else if (installed && !selected && started.current !== `select:${id}`) {
      started.current = `select:${id}`;
      void onModel("select", id);
    }
  }, [id, installed, selected, failed, busy, onModel]);
  return null;
}

/** Celebrates, then moves on, when a permission flips to granted after asking. */
function useAdvanceOnGrant(
  granted: boolean,
  asked: boolean,
  onNext: () => void,
) {
  const latest = useRef(onNext);
  latest.current = onNext;
  useEffect(() => {
    if (!granted || !asked) return;
    const timer = window.setTimeout(() => latest.current(), ADVANCE_MS);
    return () => window.clearTimeout(timer);
  }, [granted, asked]);
}

function MicrophoneStep(props: {
  persona: Persona | null;
  permissions: SetupPermissions | null;
  busy: boolean;
  onRequest: (kind: "microphone") => Promise<void>;
  onNext: () => void;
}) {
  const [asked, setAsked] = useState(false);
  const state = props.permissions?.microphone;
  const granted = state === "granted";
  useAdvanceOnGrant(granted, asked, props.onNext);
  return (
    <>
      <SaidBubble persona={props.persona} on={granted} />
      <h1 id="fr-title">
        {granted ? "Jargon can hear you" : "Let Jargon hear you"}
      </h1>
      <p className="fr-lede">
        {state === "denied"
          ? "Switch Jargon on under Microphone."
          : "Only while you dictate. Audio stays on this Mac."}
      </p>

      <div className="fr-actions">
        {granted ? (
          <button className="fr-cta" data-preview-next onClick={props.onNext}>
            Continue
          </button>
        ) : (
          <>
            <button
              className="fr-cta"
              disabled={props.busy || state === "unavailable"}
              onClick={() => {
                setAsked(true);
                void props.onRequest("microphone");
              }}
            >
              {props.busy
                ? "Waiting for macOS…"
                : state === "denied"
                  ? "Open System Settings"
                  : "Allow microphone"}
            </button>
          </>
        )}
      </div>
    </>
  );
}

function AccessibilityStep(props: {
  persona: Persona | null;
  trusted: boolean;
  busy: boolean;
  onRequest: (kind: "accessibility") => Promise<void>;
  onNext: () => void;
}) {
  const [attempt, setAttempt] = useState(() => savedAttempt(store));
  const [now, setNow] = useState(() => Date.now());
  const [focused, setFocused] = useState(() => document.hasFocus());
  const [relaunching, setRelaunching] = useState(false);
  useEffect(() => {
    const tick = window.setInterval(() => setNow(Date.now()), 1000);
    const on = () => setFocused(true);
    const off = () => setFocused(false);
    window.addEventListener("focus", on);
    window.addEventListener("blur", off);
    return () => {
      window.clearInterval(tick);
      window.removeEventListener("focus", on);
      window.removeEventListener("blur", off);
    };
  }, []);
  const recovery = accessibilityRecovery({
    trusted: props.trusted,
    attempt,
    now,
    focused,
  });
  // A grant seen after asking (including right after a relaunch) advances once.
  const asked = attempt.requestedAt !== null;
  useAdvanceOnGrant(props.trusted, asked, () => {
    saveAttempt(store, { requestedAt: null, relaunched: false });
    props.onNext();
  });
  const ask = () => {
    const next = { requestedAt: Date.now(), relaunched: false };
    saveAttempt(store, next);
    setAttempt(next);
    void props.onRequest("accessibility");
  };
  const relaunch = () => {
    saveAttempt(store, { ...attempt, relaunched: true });
    setRelaunching(true);
    void invoke("setup_relaunch").catch(() => setRelaunching(false));
  };
  return (
    <>
      <TypingPreview granted={props.trusted} {...landingFor(props.persona)} />
      <h1 id="fr-title">
        {props.trusted ? "Jargon can type for you" : "Type into any app"}
      </h1>
      <p className="fr-lede">
        {props.trusted
          ? "Your words land wherever you're typing."
          : "Jargon needs Accessibility to type your words. Switch it on. We'll notice."}
      </p>

      {recovery !== "wait" && (
        <div className="fr-callout" role="status">
          <StepIcon name="relaunch" />
          <div>
            <strong>
              {recovery === "relaunch"
                ? "Already switched on?"
                : "Still not working?"}
            </strong>
            <span>
              {recovery === "relaunch"
                ? "macOS applies it after a quick relaunch."
                : "Remove Jargon from the list with −, then allow it again."}
            </span>
          </div>
        </div>
      )}
      <div className="fr-actions">
        {props.trusted ? (
          <button className="fr-cta" data-preview-next onClick={props.onNext}>
            Continue
          </button>
        ) : (
          <>
            {recovery === "relaunch" ? (
              <button
                className="fr-cta"
                disabled={relaunching}
                onClick={relaunch}
              >
                {relaunching ? "Relaunching…" : "Relaunch Jargon"}
              </button>
            ) : (
              <button className="fr-cta" disabled={props.busy} onClick={ask}>
                {recovery === "reset" ? "Allow again" : "Allow Accessibility"}
              </button>
            )}
            {recovery === "reset" && (
              <button
                className="fr-quiet"
                disabled={relaunching}
                onClick={relaunch}
              >
                Relaunch
              </button>
            )}
          </>
        )}
      </div>
    </>
  );
}
