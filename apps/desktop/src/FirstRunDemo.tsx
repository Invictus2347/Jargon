import { useEffect, useState } from "react";
import { PERSONAS, isFiller, type Persona } from "./firstRunLogic";
import { SuccessCheck, reducedMotion } from "./FirstRunParts";

// The pitch in one loop: a rambling spoken thought becomes a crisp message.
const EXAMPLES = [
  {
    kind: "AI prompt",
    chip: "Prompts",
    said: "um okay so the login thing is broken again, I think when people use Google, can you like find out why and uh maybe add a test",
    wrote: [
      "Fix Google sign-in on the login page.",
      "1. Reproduce it with a Google account.",
      "2. Find the root cause.",
      "3. Add a regression test.",
    ],
  },
  {
    kind: "Message",
    chip: "Messages",
    said: "hey so I'm gonna be like ten minutes late, traffic is bad, uh just start without me and I'll catch up",
    wrote: [
      "Running 10 minutes late (traffic).",
      "Start without me; I'll catch up.",
    ],
  },
  {
    kind: "Email",
    chip: "Email",
    said: "can you tell Sam, um, the invoice thing, the March one, it's still not paid and we kind of need it by Friday",
    wrote: [
      "Hi Sam,",
      "The March invoice is still unpaid. Could you settle it by Friday?",
      "Thanks!",
    ],
  },
];
const WORD_MS = 85;
const HOLD_MS = 3800;

export function RewriteDemo(props: {
  persona: Persona | null;
  onPersona: (persona: Persona) => void;
}) {
  const pinned = props.persona ? PERSONAS.indexOf(props.persona) : null;
  const [cycled, setCycled] = useState(0);
  const [round, setRound] = useState(0);
  const index = pinned ?? cycled;
  const [phase, setPhase] = useState<"speak" | "clean">("speak");
  const [shown, setShown] = useState(0);
  const still = reducedMotion();
  const example = EXAMPLES[index];
  const words = example.said.split(" ");
  const count = words.length;

  useEffect(() => {
    if (still) {
      setShown(count);
      setPhase("clean");
      return;
    }
    setPhase("speak");
    setShown(0);
    const timers: number[] = [];
    for (let i = 0; i < count; i++)
      timers.push(window.setTimeout(() => setShown(i + 1), i * WORD_MS));
    const spoken = count * WORD_MS;
    timers.push(window.setTimeout(() => setPhase("clean"), spoken + 450));
    timers.push(
      window.setTimeout(() => {
        if (pinned === null) setCycled((i) => (i + 1) % EXAMPLES.length);
        else setRound((r) => r + 1);
      }, spoken + HOLD_MS),
    );
    return () => timers.forEach((t) => window.clearTimeout(t));
  }, [index, round, pinned, still, count]);

  return (
    <div
      className="fr-demo"
      aria-label="Example: what you say and what Jargon writes"
    >
      <div className="fr-demo-said" data-phase={phase}>
        <span className="fr-demo-label">
          <i className="fr-wave" aria-hidden="true">
            <b />
            <b />
            <b />
            <b />
          </i>
          You say
        </span>
        <p>
          {words.slice(0, shown).map((word, i) => (
            <span
              key={`${index}-${i}`}
              className={isFiller(word) ? "fr-filler" : undefined}
              data-out={isFiller(word) && phase === "clean"}
            >
              {word}{" "}
            </span>
          ))}
        </p>
      </div>
      <div className="fr-demo-arrow" data-phase={phase} aria-hidden="true">
        <svg viewBox="0 0 24 24" width="18" height="18">
          <path d="M12 3v18M5 14l7 7 7-7" />
        </svg>
      </div>
      <div className="fr-demo-wrote" data-phase={phase}>
        <span className="fr-demo-label">
          <i className="fr-spark" aria-hidden="true">
            ✦
          </i>
          Prompt mode · {example.kind}
        </span>
        {phase === "speak" ? (
          <div className="fr-skeleton" key={`s-${index}`} aria-hidden="true">
            <span className="fr-shimmer" />
            <span className="fr-shimmer" />
            <span className="fr-shimmer" data-short="true" />
          </div>
        ) : (
          example.wrote.map((line, i) => (
            <p
              key={`${index}-${i}`}
              style={{ animationDelay: `${120 + i * 90}ms` }}
            >
              {line}
            </p>
          ))
        )}
      </div>
      <div
        className="fr-persona"
        role="radiogroup"
        aria-label="I mostly write"
        onKeyDown={(event) => {
          // WAI-ARIA radio group: arrows move and select, wrapping at the ends.
          const step =
            event.key === "ArrowRight" || event.key === "ArrowDown"
              ? 1
              : event.key === "ArrowLeft" || event.key === "ArrowUp"
                ? -1
                : 0;
          if (!step) return;
          event.preventDefault();
          const next = (index + step + PERSONAS.length) % PERSONAS.length;
          props.onPersona(PERSONAS[next]);
          event.currentTarget
            .querySelectorAll<HTMLElement>('[role="radio"]')
            [next]?.focus();
        }}
      >
        <span>I mostly write</span>
        {EXAMPLES.map((item, i) => (
          <button
            key={item.kind}
            role="radio"
            aria-checked={props.persona === PERSONAS[i]}
            tabIndex={i === index ? 0 : -1}
            data-active={i === index}
            onClick={() => props.onPersona(PERSONAS[i])}
          >
            {item.chip}
          </button>
        ))}
      </div>
    </div>
  );
}

/** The persona's example, shared by the step heroes so the story stays one story. */
function example(persona: Persona | null) {
  return EXAMPLES[persona ? PERSONAS.indexOf(persona) : 0];
}

const APPS = ["Editor", "Messages", "Mail"];
/** Accessibility: where the clear version lands, in the persona's app. */
export function landingFor(persona: Persona | null) {
  const i = persona ? PERSONAS.indexOf(persona) : 1;
  return { title: APPS[i], text: EXAMPLES[i].wrote.join("\n") };
}

/** Microphone: the messy words, as spoken. */
export function SaidBubble({
  persona,
  on,
}: {
  persona: Persona | null;
  on: boolean;
}) {
  const said = example(persona).said;
  return (
    <div className="fr-story fr-story-said" data-on={on} aria-hidden="true">
      <span className="fr-demo-label">
        <i className="fr-wave">
          <b />
          <b />
          <b />
          <b />
        </i>
        {on ? "Jargon hears" : "You say"}
        {on && <SuccessCheck size={20} />}
      </span>
      <p>
        {said.split(" ").map((word, i) => (
          <span
            key={i}
            className={isFiller(word) ? "fr-filler" : undefined}
            style={{ animationDelay: `${i * 45}ms` }}
          >
            {word}{" "}
          </span>
        ))}
      </p>
    </div>
  );
}

/** Speech model: the same words as text, made on this Mac. */
export function TranscriptCard({ persona }: { persona: Persona | null }) {
  const said = example(persona).said;
  return (
    <div className="fr-story fr-story-text" aria-hidden="true">
      <span className="fr-demo-label">Text · made on this Mac</span>
      <p>
        {said}
        <i className="fr-caret" />
      </p>
    </div>
  );
}

/** A ramble with its fillers struck, and the clear version typed in under it. */
export function BeforeAfter(props: {
  said: string;
  wrote: string[];
  label: string;
  typeIn?: boolean;
}) {
  const full = props.wrote.join("\n");
  const still = reducedMotion() || !props.typeIn;
  const [n, setN] = useState(still ? full.length : 0);
  useEffect(() => {
    if (still) {
      setN(full.length);
      return;
    }
    setN(0);
    let i = 0;
    const step = Math.max(1, Math.ceil(full.length / 50));
    const start = window.setTimeout(() => {
      const timer = window.setInterval(() => {
        i = Math.min(full.length, i + step);
        setN(i);
        if (i >= full.length) window.clearInterval(timer);
      }, 22);
      cleanup = () => window.clearInterval(timer);
    }, 450);
    let cleanup = () => {};
    return () => {
      window.clearTimeout(start);
      cleanup();
    };
  }, [full, still, props.label]);
  return (
    <div
      className="fr-story fr-story-rewrite"
      aria-label={props.wrote.join(" ")}
    >
      <p className="fr-story-before" aria-hidden="true">
        {props.said.split(" ").map((word, i) => (
          <span
            key={i}
            className={isFiller(word) ? "fr-struck" : undefined}
            style={{ animationDelay: `${200 + i * 25}ms` }}
          >
            {word}{" "}
          </span>
        ))}
      </p>
      <div className="fr-story-after" aria-hidden="true">
        <span className="fr-demo-label">
          <i className="fr-spark">✦</i>
          {props.label}
        </span>
        {/* The full text reserves the height; the typed copy sits on top of it. */}
        <p className="fr-typed-lines">
          <span className="fr-typed-reserve">{full}</span>
          <span className="fr-typed-live">
            {full.slice(0, n)}
            {n < full.length && <i className="fr-caret" />}
          </span>
        </p>
      </div>
    </div>
  );
}

/** Rewriter: the persona's ramble rewritten, credited to the chosen provider. */
export function RewritePreview({
  persona,
  via,
  connected,
}: {
  persona: Persona | null;
  via: string | null;
  connected: boolean;
}) {
  const item = example(persona);
  return (
    <BeforeAfter
      said={item.said}
      wrote={item.wrote}
      label={
        via ? `${item.kind} · via ${via}${connected ? " ✓" : ""}` : item.kind
      }
      typeIn={connected}
    />
  );
}
