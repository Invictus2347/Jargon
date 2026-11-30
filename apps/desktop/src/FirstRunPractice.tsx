import { useCallback, useEffect, useRef, useState } from "react";
import { useLatest } from "./useLatest";
import { useSessionKey } from "./useSessionKey";
import { listen } from "@tauri-apps/api/event";
import type { CompositionView, DictationSnapshot } from "./generated/contracts";
import { compositionCommand, defaultComposeOptions } from "./compositionIpc";
import { savedDefault } from "./providers-default";
import { useReadyProviders } from "./FirstRunRewrite";
import { AppWindow, SuccessCheck, reducedMotion } from "./FirstRunParts";
import { shortcutParts } from "./shortcut";
import { ShortcutRecorder } from "./ShortcutRecorder";
import {
  isFiller,
  rewardStats,
  practiceKey,
  practiceOutcome,
  practiceReps,
  lessonStat,
  saveStat,
  type Persona,
  type PracticeKey,
} from "./firstRunLogic";
import { sessionModeEntry } from "./sessionEntry";

const store = (() => {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
})();

const same = (
  a: DictationSnapshot["session"] | undefined,
  b: DictationSnapshot["session"] | undefined,
) =>
  !!a &&
  !!b &&
  a.session_id === b.session_id &&
  a.generation === b.generation &&
  a.revision_id === b.revision_id;

function rewriteText(view: CompositionView | null) {
  const review = view?.review;
  if (!review) return null;
  if (review.final_text) return review.final_text;
  return review.result.status === "proposed" ? review.result.text : null;
}

/** Real compose on the practice transcript, with the same send preview as the app. */
function useRewrite(session: DictationSnapshot["session"] | null) {
  const [view, setView] = useState<CompositionView | null>(null);
  const [error, setError] = useState("");
  const key = useSessionKey(session);
  useEffect(() => {
    setView(null);
    setError("");
    if (!key) return;
    let disposed = false;
    let release: (() => void) | undefined;
    const accept = (next: CompositionView | null) => {
      if (!disposed && next && same(next.session, key))
        setView((old) => (old && old.sequence > next.sequence ? old : next));
    };
    void listen<CompositionView>("composition-status-v1", ({ payload }) =>
      accept(payload),
    ).then((stop) => (disposed ? stop() : (release = stop)));
    const read = () =>
      void compositionCommand<CompositionView | null>({
        kind: "get",
        session: key,
      })
        .then(accept)
        .catch(() => {});
    read();
    const timer = window.setInterval(read, 1000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      release?.();
    };
  }, [key]);
  const run = useCallback(
    async (kind: "compose" | "send") => {
      if (!session) return;
      setError("");
      try {
        const next = await compositionCommand<CompositionView | null>(
          kind === "compose"
            ? {
                kind,
                session,
                options: { ...defaultComposeOptions, intent: "prompt" },
                rewrite_expanded_prompt: false,
              }
            : {
                kind,
                session,
                preview_id: view?.remote_preview?.previewId ?? "",
                always_send: false,
              },
        );
        if (next && "phase" in next && same(next.session, session))
          setView(next);
      } catch (reason) {
        setError(reason instanceof Error ? reason.message : String(reason));
      }
    },
    [session, view?.remote_preview?.previewId],
  );
  return { view, error, run };
}

const BARS = 15;
/** Drives --level and the bar heights from the real capture-meter-v2 feed. */
function useMicLevel(active: boolean) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!active) return;
    let target = 0;
    let level = 0;
    let frame = 0;
    let last = 0;
    const history = Array<number>(BARS).fill(0);
    let disposed = false;
    let release: (() => void) | undefined;
    void listen<{ level: number }>("capture-meter-v2", ({ payload }) => {
      target = Math.max(0, Math.min(1, payload.level));
    }).then((stop) => (disposed ? stop() : (release = stop)));
    const tick = (now: number) => {
      level += (target - level) * 0.35;
      const el = host.current;
      if (el) {
        el.style.setProperty("--level", level.toFixed(3));
        if (now - last > 70) {
          last = now;
          history.shift();
          history.push(level);
          el.querySelectorAll<HTMLElement>(".fr-level-bars i").forEach(
            (bar, i) =>
              bar.style.setProperty(
                "--h",
                Math.max(0.12, history[i]).toFixed(3),
              ),
          );
        }
      }
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => {
      disposed = true;
      cancelAnimationFrame(frame);
      release?.();
    };
  }, [active]);
  return host;
}

/** A soft two-note chime. Skipped under reduced motion or when sounds are off. */
function chime() {
  try {
    if (reducedMotion() || localStorage.getItem("jargon.sounds") === "off")
      return;
    const Ctx =
      window.AudioContext ??
      (window as unknown as { webkitAudioContext?: typeof AudioContext })
        .webkitAudioContext;
    if (!Ctx) return;
    const ctx = new Ctx();
    [660, 990].forEach((freq, i) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      const t = ctx.currentTime + i * 0.11;
      osc.type = "sine";
      osc.frequency.value = freq;
      gain.gain.setValueAtTime(0, t);
      gain.gain.linearRampToValueAtTime(0.045, t + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, t + 0.35);
      osc.connect(gain).connect(ctx.destination);
      osc.start(t);
      osc.stop(t + 0.4);
    });
    window.setTimeout(() => void ctx.close(), 900);
  } catch {
    /* sound is a garnish */
  }
}

const KEY_NAME: Record<PracticeKey, string> = {
  dictation: "Dictation",
  prompt: "Prompt",
};
/** The keycaps for a practice key; null when that key has no shortcut saved. */
function keysFor(
  key: PracticeKey,
  dictation: string | null | undefined,
  prompt: string | null | undefined,
) {
  const accelerator =
    key === "prompt" ? prompt : dictation || "Control+Shift+Space";
  return accelerator ? shortcutParts(accelerator, "mac") : null;
}

const OWN_APP: Record<Persona, string> = {
  prompts: "Editor",
  messages: "Messages",
  email: "Mail",
};
const HELD = ["requesting_permission", "loading_model", "arming", "recording"];
const REP_KEY = "jargon.first-run.rep";
type RepResult = {
  said: string;
  wrote: string;
  seconds: number;
  rewritten: boolean;
  session: string | null;
  kind: string;
  /** The rep was passed over (Prompt with no text model); it adds nothing. */
  skipped?: boolean;
};
type RepStage = "await" | "landed" | "typing" | "won";

type LessonProps = {
  snapshot: DictationSnapshot | null;
  persona: Persona;
  shortcut: string | null | undefined;
  /** The saved Prompt shortcut, the only key that rewrites in practice. */
  promptShortcut?: string | null;
  /** Saves a new dictation shortcut; another app may own the default one. */
  onShortcut?: (accelerator: string) => void | Promise<void>;
  canRecord: boolean;
  blocker: "model" | "microphone" | null;
  modelPercent: number | null;
  busy: boolean;
  onStart: () => void;
  onStop: () => void;
  onFix: (blocker: "model" | "microphone" | "rewrite") => void;
  onDismiss: () => void;
  onNext: () => void;
};

/** Three short reps (plain Dictation, a prompt, your own words), then the payoff. */
export function PracticeStep(props: LessonProps) {
  const [rep, setRep] = useState(() => {
    const saved = Number(store?.getItem(REP_KEY));
    return Number.isInteger(saved) && saved >= 0 && saved <= 2 ? saved : 0;
  });
  const [results, setResults] = useState<RepResult[]>([]);
  const autoSend = useRef(false);
  const { ready } = useReadyProviders(false);
  const provider = savedDefault();
  const canRewrite = !!provider && !!ready?.[provider];
  const reps = practiceReps(props.persona);
  const won = results.length > rep;
  const last = rep === reps.length - 1;
  const go = (next: number) => {
    setRep(next);
    try {
      store?.setItem(REP_KEY, String(next));
    } catch {
      /* resume is a convenience */
    }
  };
  const stat = (all: RepResult[]) =>
    saveStat(
      store,
      lessonStat(
        all.filter((item) => !item.skipped),
        "prompt",
      ),
    );
  const complete = (result: RepResult) => {
    const all = [...results, result];
    setResults(all);
    stat(all);
    // The practice field kept the session open for its rewrite. End it now so
    // the next hold of the shortcut starts the next rep.
    if (props.snapshot?.phase === "ready") props.onDismiss();
  };
  // The win stays on screen until the user moves on: Next, Return, or the
  // shortcut itself (a new recording session starts the next rep).
  const advance = useCallback(
    (byShortcut: boolean) => {
      if (last) {
        try {
          store?.removeItem(REP_KEY);
        } catch {
          /* ignore */
        }
        if (props.snapshot?.phase === "ready") props.onDismiss();
        props.onNext();
        return;
      }
      if (!byShortcut && props.snapshot?.phase === "ready") props.onDismiss();
      go(rep + 1);
    },
    [last, rep, props],
  );
  const phase = props.snapshot?.phase ?? "idle";
  const startedNew = HELD.includes(phase);
  useEffect(() => {
    if (won && !last && startedNew) advance(true);
  }, [won, last, startedNew, advance]);
  useEffect(() => {
    if (!won) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        advance(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [won, advance]);
  const nextKey = reps[rep + 1]
    ? practiceKey(reps[rep + 1].kind, canRewrite)
    : null;
  const nextKeys = nextKey
    ? keysFor(nextKey, props.shortcut, props.promptShortcut)?.join(" ")
    : null;

  const pips = (
    <div className="fr-pips" aria-label={`Rep ${rep + 1} of 3`}>
      {reps.map((item, i) => (
        <span
          key={item.kind}
          data-state={
            i < results.length
              ? results[i]?.skipped
                ? "skipped"
                : "done"
              : i === rep
                ? "current"
                : "todo"
          }
        >
          {i < results.length ? (results[i]?.skipped ? "–" : "✓") : i + 1}
        </span>
      ))}
    </div>
  );

  const def = reps[rep];
  // Prompt needs a text model. Say so plainly, and let the lesson go on.
  const needsModel = def.kind === "prompt" && ready !== null && !canRewrite;
  const skipRep = () => {
    const all = [
      ...results,
      {
        said: "",
        wrote: "",
        seconds: Number.POSITIVE_INFINITY,
        rewritten: false,
        session: null,
        kind: def.kind,
        skipped: true,
      },
    ];
    setResults(all);
    stat(all);
    go(rep + 1);
  };
  return (
    <>
      {pips}
      {needsModel ? (
        <>
          <h1 id="fr-title">Prompt needs a text model</h1>
          <p className="fr-lede">
            Prompt turns a rough spoken request into a clean prompt, and a text
            model does the rewriting. Dictation, which you just tried, needs
            none.
          </p>
          <div className="fr-actions">
            <button className="fr-cta" onClick={() => props.onFix("rewrite")}>
              Connect a text model
            </button>
            <button className="fr-quiet" data-preview-next onClick={skipRep}>
              Skip Prompt
            </button>
          </div>
        </>
      ) : (
        <Rep
          key={rep}
          {...props}
          kind={def.kind}
          app={def.kind === "own" ? OWN_APP[props.persona] : def.app}
          rep={rep}
          line={def.line}
          canRewrite={canRewrite}
          autoSend={autoSend}
          staleSession={results.at(-1)?.session ?? null}
          onComplete={complete}
          onSkip={() => {
            props.onDismiss();
            props.onNext();
          }}
        />
      )}
      {won && (
        <div className="fr-next" data-preview-busy={undefined}>
          <button
            className="fr-cta fr-slide-in"
            data-preview-next
            onClick={() => advance(false)}
          >
            {last ? "Finish" : "Next"} <kbd>↩</kbd>
          </button>
          {!last && nextKeys && (
            <span className="fr-next-hint">
              or hold {nextKeys} for the next one
            </span>
          )}
        </div>
      )}
    </>
  );
}

function Rep(
  props: LessonProps & {
    kind: string;
    rep: number;
    app: string;
    line: string;
    canRewrite: boolean;
    autoSend: { current: boolean };
    staleSession: string | null;
    onComplete: (result: RepResult) => void;
    onSkip: () => void;
  },
) {
  const { snapshot } = props;
  const phase = snapshot?.phase ?? "idle";
  const held = HELD.includes(phase);
  const recording = phase === "recording" || phase === "arming";
  const working = phase === "transcribing";
  const key = practiceKey(props.kind, props.canRewrite);
  const keys = keysFor(key, props.shortcut, props.promptShortcut);
  const dictationKeys = keysFor(
    "dictation",
    props.shortcut,
    props.promptShortcut,
  );
  const promptKeys = keysFor("prompt", props.shortcut, props.promptShortcut);

  const [field, setField] = useState("");
  const [clicked, setClicked] = useState(false);
  useEffect(() => {
    if (!HELD.includes(snapshot?.phase ?? "idle")) setClicked(false);
  }, [snapshot?.phase]);
  const [said, setSaid] = useState("");
  const [stage, setStage] = useState<RepStage>("await");
  const fieldRef = useRef<HTMLTextAreaElement>(null);
  const started = useRef<number | null>(null);
  const spoke = useRef(0);
  const session = useRef<DictationSnapshot["session"]>(null);
  const done = useRef(props.onComplete);
  done.current = props.onComplete;

  // Timing and the session to rewrite come from the real dictation events.
  useEffect(() => {
    if (recording && started.current === null) started.current = Date.now();
    if (!recording && started.current !== null && spoke.current === 0)
      spoke.current = (Date.now() - started.current) / 1000;
    if (snapshot?.session) session.current = snapshot.session;
  }, [recording, snapshot?.session]);

  // Which key started this recording comes from the native receipt, never from
  // the transcript. Only a Prompt-key session may rewrite without a click.
  const [entry, setEntry] = useState<string | null>(null);
  const [asked, setAsked] = useState(false);
  useEffect(() => {
    if (snapshot?.session?.session_id === props.staleSession) return;
    const receipt = sessionModeEntry(snapshot);
    if (receipt) setEntry(receipt);
  }, [snapshot, props.staleSession]);
  const outcome = practiceOutcome({
    canRewrite: props.canRewrite,
    kind: props.kind,
    entry,
    asked,
  });
  const wantsRewrite = outcome === "rewrite";
  const choosing = outcome === "choose";

  const land = useCallback((text: string) => {
    const clean = text.trim();
    if (!clean) return;
    setSaid(clean);
    setStage("landed");
  }, []);

  // Before the in-app fast path merges, the transcript arrives as a ready snapshot.
  useEffect(() => {
    if (phase !== "ready" || said || !session.current) return;
    // The previous rep's finished session may still read as ready for a moment.
    if (snapshot?.session?.session_id === props.staleSession) return;
    const text = snapshot?.original ?? snapshot?.draft ?? "";
    setField((current) => current || text);
    land(text);
  }, [
    phase,
    snapshot?.original,
    snapshot?.draft,
    snapshot?.session?.session_id,
    props.staleSession,
    said,
    land,
  ]);

  useEffect(() => {
    if (stage === "await") fieldRef.current?.focus();
  }, [stage]);

  const { view, error, run } = useRewrite(said ? session.current : null);
  const rewritten = rewriteText(view);
  const composing = view?.phase === "composing";
  const awaitingSend = view?.phase === "awaiting_send" && !!view.remote_preview;
  const unchanged = !!view?.review && view.review.result.status !== "proposed";
  const failed = view?.phase === "failed" || !!error;

  // Only the Prompt key (or an explicit click on Rewrite) asks for a rewrite.
  // The Dictation key's words are never composed.
  const fired = useRef(false);
  useEffect(() => {
    if (!said || !wantsRewrite || fired.current) return;
    fired.current = true;
    void run("compose");
  }, [said, wantsRewrite, run]);
  // Remote providers: consent once inline, then automatic for the lesson.
  useEffect(() => {
    if (awaitingSend && props.autoSend.current) void run("send");
  }, [awaitingSend, props.autoSend, run]);

  // The rewrite types into the same field the words landed in.
  const stageRef = useRef(stage);
  stageRef.current = stage;
  useEffect(() => {
    if (!rewritten || stageRef.current === "won") return;
    if (reducedMotion()) {
      setField(rewritten);
      setStage("won");
      return;
    }
    setStage("typing");
    let n = 0;
    const step = Math.max(1, Math.ceil(rewritten.length / 60));
    const timer = window.setInterval(() => {
      n = Math.min(rewritten.length, n + step);
      setField(rewritten.slice(0, n));
      if (n >= rewritten.length) {
        window.clearInterval(timer);
        window.setTimeout(() => setStage("won"), 200);
      }
    }, 24);
    return () => window.clearInterval(timer);
  }, [rewritten]);

  // A rep is won by a rewrite, an already-clear take, or plain words landing
  // (Dictation, or no text model). A prompt rep waits for the user's choice.
  const completed = useRef(false);
  // The rep's kind as rendered; a change to it alone does not complete a rep.
  const kind = useLatest(props.kind);
  useEffect(() => {
    if (completed.current) return;
    const result = (wrote: string, rewrote: boolean) => {
      completed.current = true;
      return {
        said,
        wrote,
        // Only measured speaking time; unmeasured takes never claim time saved.
        seconds: spoke.current || Number.POSITIVE_INFINITY,
        rewritten: rewrote,
        kind: kind.current,
        session: session.current?.session_id ?? null,
      };
    };
    if (stage === "won" && rewritten) {
      chime();
      done.current(result(rewritten, true));
    } else if (unchanged) done.current(result(said, true));
    else if (said && outcome === "plain") done.current(result(said, false));
  }, [stage, rewritten, unchanged, said, outcome, kind]);

  // Never hang on "Making it clear": 20 s without a rewrite (or an error) falls back.
  const [timedOut, setTimedOut] = useState(false);
  const waiting =
    !!said && wantsRewrite && !rewritten && !unchanged && !awaitingSend;
  useEffect(() => {
    if (!waiting || failed) return;
    const timer = window.setTimeout(() => setTimedOut(true), 20000);
    return () => window.clearTimeout(timer);
  }, [waiting, failed, view?.sequence]);
  const stuck = waiting && (failed || timedOut);
  const retry = () => {
    setTimedOut(false);
    void run("compose");
  };

  const level = useMicLevel(recording);
  const stats =
    rewritten && stage === "won" ? rewardStats(said, rewritten) : null;
  const showEvidence = !!said;
  const title =
    stage === "won"
      ? "Clean."
      : stuck || (said && outcome !== "rewrite")
        ? "Got every word."
        : awaitingSend
          ? "One quick check"
          : said
            ? "Making it clear…"
            : recording
              ? "Listening…"
              : working
                ? "Writing it down…"
                : props.kind === "message"
                  ? "Text a friend"
                  : props.kind === "email"
                    ? "Write an email"
                    : props.kind === "prompt"
                      ? key === "prompt"
                        ? "Brief an AI"
                        : "Say a request"
                      : "Your own words";
  const words = said.split(" ");

  return (
    <>
      <h1 id="fr-title">{title}</h1>
      <div
        className="fr-live-keys"
        ref={level}
        data-held={held}
        data-done={!!said}
      >
        {keys && (
          <span className="fr-keycaps" aria-hidden="true">
            {keys.map((cap, i) => (
              <kbd
                key={`${cap}-${i}`}
                className={cap.length > 1 ? "fr-key fr-key-wide" : "fr-key"}
              >
                {cap}
              </kbd>
            ))}
          </span>
        )}
        <div className="fr-level-bars" aria-hidden="true">
          {Array.from({ length: BARS }, (_, i) => (
            <i key={i} />
          ))}
        </div>
      </div>
      {/* One fixed slot: the script to read, then the same words as evidence. */}
      <div className="fr-script" data-evidence={showEvidence}>
        {showEvidence ? (
          <>
            <span className="fr-demo-label">You said</span>
            <p aria-label={said}>
              {words.map((word, i) => (
                <span
                  key={i}
                  className={
                    isFiller(word) && wantsRewrite ? "fr-struck" : undefined
                  }
                  style={{
                    animationDelay: `${
                      words.slice(0, i).filter(isFiller).length * 120
                    }ms`,
                  }}
                >
                  {word}{" "}
                </span>
              ))}
            </p>
          </>
        ) : props.blocker === "model" ? (
          <p className="fr-script-note">
            Speech model still downloading
            {props.modelPercent !== null
              ? ` · ${props.modelPercent}%`
              : ""}.{" "}
            <button className="fr-link" onClick={() => props.onFix("model")}>
              Check it
            </button>
          </p>
        ) : props.blocker === "microphone" ? (
          <p className="fr-script-note">
            The microphone is off.{" "}
            <button
              className="fr-link"
              onClick={() => props.onFix("microphone")}
            >
              Turn it on
            </button>
          </p>
        ) : (
          <>
            <span className="fr-demo-label">
              {held
                ? clicked
                  ? "Click Stop when done"
                  : "Talk, then let go"
                : keys
                  ? `Hold the ${KEY_NAME[key]} keys and say`
                  : "Click record and say"}
            </span>
            <p className="fr-script-line">
              {props.line ? `“${props.line}”` : "Anything you'd normally type."}
            </p>
          </>
        )}
      </div>
      <AppWindow title={props.app} className="fr-practice-window">
        <textarea
          ref={fieldRef}
          className="fr-window-input"
          data-stage={stage}
          data-composing={waiting && !stuck}
          data-practice-kind={props.kind}
          data-practice-line={props.line}
          data-dictation-keep-session
          aria-label={`${props.app} message`}
          placeholder={held ? "" : "Your words land here."}
          value={field}
          readOnly={stage === "typing" || composing}
          onChange={(event) => {
            const value = event.target.value;
            setField(value);
            // The in-app fast path types the transcript into this focused field.
            if (!said && started.current !== null) land(value);
          }}
        />
        {stage === "won" && (
          <span className="fr-window-check">
            <SuccessCheck size={22} />
          </span>
        )}
        {waiting && !stuck && (
          <div className="fr-window-work" aria-hidden="true">
            <span className="fr-demo-label">
              <i className="fr-spark">✦</i> Rewriting
            </span>
            <span className="fr-shimmer" />
            <span className="fr-shimmer" data-short="true" />
          </div>
        )}
      </AppWindow>
      <div className="fr-below" data-rep={props.rep}>
        {stats ? (
          <div className="fr-stats" role="status">
            {stats.fillers > 0 && (
              <span>
                <b>−{stats.fillers}</b> filler{stats.fillers === 1 ? "" : "s"}
              </span>
            )}
            {stats.shorter > 0 && (
              <span style={{ animationDelay: "90ms" }}>
                <b>{stats.shorter}%</b> shorter
              </span>
            )}
          </div>
        ) : awaitingSend && !props.autoSend.current && view?.remote_preview ? (
          <div className="fr-card fr-send">
            <p>
              Rewrites go to <strong>{host(view.remote_preview.origin)}</strong>
              . Send this one and the rest of the lesson?
            </p>
            <details>
              <summary>See exactly what's sent</summary>
              <pre>{view.remote_preview.exactJson}</pre>
            </details>
            <button
              className="fr-cta"
              onClick={() => {
                props.autoSend.current = true;
                void run("send");
              }}
            >
              Send
            </button>
          </div>
        ) : stuck ? (
          <p role="alert" className="fr-hint">
            {error || view?.error || "The text model is taking too long."}
          </p>
        ) : choosing && said ? (
          <p className="fr-hint" role="status">
            Not rewritten: only the Prompt key
            {promptKeys && (
              <>
                {" "}
                <Chord keys={promptKeys} />
              </>
            )}{" "}
            rewrites on its own. Rewrite this one with your text model, or keep
            it as said.
          </p>
        ) : said && outcome === "plain" ? (
          <p className="fr-hint">
            {props.canRewrite ? (
              <>
                That is Dictation: exactly what you said, no rewriting.
                {promptKeys && (
                  <>
                    {" "}
                    Prompt <Chord keys={promptKeys} /> is the key that rewrites.
                  </>
                )}
              </>
            ) : (
              <>
                Words land exactly as you said them, like Dictation.{" "}
                <button
                  className="fr-link"
                  onClick={() => props.onFix("rewrite")}
                >
                  Connect a text model
                </button>{" "}
                to rewrite with the Prompt key.
              </>
            )}
          </p>
        ) : !said ? (
          <p className="fr-hint">
            {key === "prompt" ? (
              <>
                Prompt
                {promptKeys && (
                  <>
                    {" "}
                    <Chord keys={promptKeys} />
                  </>
                )}{" "}
                rewrites what you say into a clean prompt with your text model.
                {dictationKeys && (
                  <>
                    {" "}
                    Dictation <Chord keys={dictationKeys} /> pastes exactly what
                    you say.
                  </>
                )}
              </>
            ) : (
              <>
                Dictation
                {dictationKeys && (
                  <>
                    {" "}
                    <Chord keys={dictationKeys} />
                  </>
                )}{" "}
                pastes exactly what you say, with no rewriting.
                {props.canRewrite && promptKeys && (
                  <>
                    {" "}
                    Prompt <Chord keys={promptKeys} /> is the key that rewrites.
                  </>
                )}
              </>
            )}
          </p>
        ) : null}
      </div>
      <div
        className="fr-actions"
        data-preview-busy={
          (waiting && !stuck) || stage === "typing" ? "" : undefined
        }
      >
        {stuck && (
          <>
            <button className="fr-cta" onClick={retry}>
              Retry
            </button>
            <button
              className="fr-quiet"
              onClick={() => {
                completed.current = true;
                done.current({
                  said,
                  wrote: said,
                  seconds: spoke.current || Number.POSITIVE_INFINITY,
                  rewritten: false,
                  kind: props.kind,
                  session: session.current?.session_id ?? null,
                });
              }}
            >
              Skip this one
            </button>
          </>
        )}
        {choosing && said && (
          <>
            <button
              className="fr-cta"
              onClick={() => {
                setAsked(true);
              }}
            >
              Rewrite with my text model
            </button>
            <button
              className="fr-quiet"
              onClick={() => {
                completed.current = true;
                done.current({
                  said,
                  wrote: said,
                  seconds: spoke.current || Number.POSITIVE_INFINITY,
                  rewritten: false,
                  kind: props.kind,
                  session: session.current?.session_id ?? null,
                });
              }}
            >
              Keep as said
            </button>
          </>
        )}
        {!said && (
          <>
            <button
              className="fr-quiet"
              disabled={
                props.busy || working || (!recording && !props.canRecord)
              }
              onClick={() => {
                setClicked(true);
                if (recording) props.onStop();
                else props.onStart();
              }}
            >
              {recording ? "Stop" : "Or click to record"}
            </button>
            <button
              className="fr-quiet"
              data-preview-next
              onClick={props.onSkip}
            >
              Skip practice
            </button>
          </>
        )}
      </div>
      {!said && props.onShortcut && key === "dictation" && (
        <p className="fr-hint fr-rebind">
          Keys not responding? Change them
          <ShortcutRecorder
            label="Dictation shortcut"
            value={props.shortcut ?? null}
            disabled={props.busy || held || working}
            onChange={(next) => {
              if (next) return props.onShortcut?.(next);
            }}
          />
        </p>
      )}
    </>
  );
}

/** A shortcut inside a sentence; it never breaks across lines. */
function Chord({ keys }: { keys: string[] }) {
  return <span className="fr-chord">({keys.join("\u00a0")})</span>;
}

function host(origin: string) {
  try {
    return new URL(origin).host;
  } catch {
    return origin;
  }
}
