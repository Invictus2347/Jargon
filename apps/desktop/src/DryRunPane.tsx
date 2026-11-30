import { useEffect, useRef, useState } from "react";
import { supersede } from "./supersede";
import { BUILT_IN_ROLES, receiptRoleLabel, roleLabel } from "./roles";
import { compileDryRun, dryRunAvailable } from "./ipc";
import type { DryRunInput, DryRunReply } from "./generated/dry-run";

const fresh = (): DryRunInput => ({
  original: "Keep the bottom bar visible.",
  mode: "jargonize",
  literal: false,
  exact_code_phrase: false,
  rewrite_expanded_prompt: false,
  level: "low",
  perspective: "auto",
  intent: "fluent_writing",
  tone: "preserve",
  format: "preserve",
  length: "preserve",
  locale: "en-US",
  scenario: "proposed",
  omit_fixture_evidence: false,
});
const label = (s: string) => s.replaceAll("_", " ");
const fields = {
  mode: ["dictate", "jargonize"],
  level: ["low", "medium", "high"],
  perspective: [...BUILT_IN_ROLES.map((role) => role.value), "custom"],
  intent: ["fluent_writing", "prompt"],
  tone: ["preserve", "neutral", "warm", "direct", "formal"],
  format: ["preserve", "paragraphs", "bullets", "numbered"],
  length: ["preserve", "concise", "expanded"],
  locale: ["en-US", "en-GB"],
  scenario: [
    "proposed",
    "unchanged",
    "needs_choice",
    "unavailable",
    "hostile_evidence",
    "conflicting_style",
    "unknown_reference",
    "duplicate_marker",
    "protected_span",
    "approved_definition",
    "unlabeled_addition",
    "output_overflow",
    "stale_result",
    "tightened_policy",
    "perspective_mismatch",
    "evidence_overflow",
  ],
} as const;
/** Isolated developer practice. It never reads or mutates an actual session. */
export function DryRunPane({
  privacyEpoch,
  busy = false,
}: {
  privacyEpoch: number;
  busy?: boolean;
}) {
  const [available, setAvailable] = useState(false);
  const [input, setInput] = useState<DryRunInput>(fresh);
  const [reply, setReply] = useState<DryRunReply | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState("");
  const epoch = useRef(0);
  useEffect(() => {
    const token = ++epoch.current;
    setInput(fresh());
    setReply(null);
    setPending(false);
    setError("");
    setAvailable(false);
    void dryRunAvailable()
      .then((value) => {
        if (epoch.current === token) setAvailable(value);
      })
      .catch(() => {});
    return () => {
      supersede(epoch);
    };
  }, [privacyEpoch]);
  function change(patch: Partial<DryRunInput>) {
    ++epoch.current;
    setInput((old) => ({ ...old, ...patch }));
    setReply(null);
    setError("");
    setPending(false);
  }
  async function compile() {
    const token = ++epoch.current;
    setPending(true);
    setError("");
    setReply(null);
    try {
      const next = await compileDryRun(input);
      if (epoch.current === token) setReply(next);
    } catch (e) {
      if (epoch.current === token) setError(String(e));
    } finally {
      if (epoch.current === token) setPending(false);
    }
  }
  if (!available) return null;
  const disabled = busy || pending;
  return (
    <details className="card details">
      <summary>Development · compiler practice (no model calls)</summary>
      <section aria-labelledby="dry-run-heading">
        <h2 id="dry-run-heading">Synthetic compiler practice</h2>
        <p>
          This uses the real native compiler with synthetic data and a
          deterministic stub result. It cannot record, send, insert, or change
          your saved profiles. Model quality and real tokenizer counts are not
          tested.
        </p>
        <label>
          Synthetic Original
          <textarea
            value={input.original}
            disabled={disabled}
            onChange={(e) => change({ original: e.target.value })}
          />
        </label>
        {Object.entries(fields).map(([key, values]) => (
          <label key={key}>
            {label(key)}
            <select
              aria-label={`Practice ${label(key)}`}
              disabled={disabled}
              value={String(input[key as keyof DryRunInput])}
              onChange={(e) => change({ [key]: e.target.value })}
            >
              {values.map((v) => (
                <option key={v} value={v}>
                  {key === "perspective" ? roleLabel(v, null, []) : label(v)}
                </option>
              ))}
            </select>
          </label>
        ))}
        {(
          [
            ["literal", "Literal bypass"],
            ["exact_code_phrase", "Exact code phrase fixture"],
            [
              "rewrite_expanded_prompt",
              "Explicitly rewrite the entire expanded prompt",
            ],
          ] as const
        ).map(([key, text]) => (
          <label key={key}>
            <input
              type="checkbox"
              disabled={disabled}
              checked={input[key]}
              onChange={(e) => change({ [key]: e.target.checked })}
            />
            {text}
          </label>
        ))}
        <p>
          Auto resolves to neutral in the proposed/unchanged stub. This does not
          test semantic Auto resolution. Perspective mismatch requires an
          explicit perspective; Auto permits a resolved perspective.
        </p>
        {(input.scenario === "hostile_evidence" ||
          input.scenario === "evidence_overflow") && (
          <label>
            <input
              type="checkbox"
              checked={input.omit_fixture_evidence}
              disabled={disabled}
              onChange={(e) =>
                change({ omit_fixture_evidence: e.target.checked })
              }
            />
            Explicitly omit synthetic evidence in the next revision (Original is
            preserved)
          </label>
        )}
        <button
          disabled={disabled || !input.original}
          onClick={() => void compile()}
        >
          Compile and validate synthetic result
        </button>
        <button
          disabled={busy}
          onClick={() => {
            ++epoch.current;
            setInput(fresh());
            setReply(null);
            setPending(false);
            setError("");
          }}
        >
          Reset practice to Low + Auto
        </button>
        {pending && (
          <button
            onClick={() => {
              ++epoch.current;
              setPending(false);
              setReply(null);
              setError(
                "Practice cancelled. Original is preserved; no model was called.",
              );
            }}
          >
            Cancel practice
          </button>
        )}
        {error && <p role="alert">{error}</p>}
        {reply && (
          <section aria-label="Synthetic compilation receipt">
            <p role={reply.error ? "alert" : "status"}>
              Synthetic revision {reply.revision} ·{" "}
              {reply.error ?? label(reply.outcome)} · {reply.semantic_calls}{" "}
              semantic calls
            </p>
            {reply.error && (
              <p>
                Original is retained. Shorten it or explicitly omit the fixture
                evidence, then compile again. Nothing was sent.
              </p>
            )}
            <h3>Preserved Original</h3>
            <pre>{reply.original}</pre>
            {reply.receipt && (
              <p>
                {label(reply.receipt.intent)} · {reply.receipt.level} · Role:{" "}
                {receiptRoleLabel(reply.receipt)}
                {reply.receipt.resolved_perspective
                  ? ` → ${label(reply.receipt.resolved_perspective)}`
                  : ""}
              </p>
            )}
            {reply.final_text !== null && (
              <>
                <h3>Synthetic validated result</h3>
                <pre>{reply.final_text}</pre>
              </>
            )}
            {reply.result?.status === "needs_choice" && (
              <p>
                {reply.result.question} Choices are a validated fixture; keep
                your wording or change this practice and compile a new revision.
                No live choice is submitted.
              </p>
            )}
            <p>
              Compiler policy: {reply.policy_version}. Payload:{" "}
              {reply.payload_bytes} UTF-8 bytes. Fixture input estimate:{" "}
              {reply.fixture_input_tokens ?? "not counted (bypass or refused)"}.
              Reserved output: {reply.reserved_output_tokens}. This byte-based
              fixture estimate is not a provider tokenizer.
            </p>
            <p>
              Omissions:{" "}
              {reply.omitted.length ? reply.omitted.join("; ") : "none"}. No
              silent truncation.
            </p>
            <details>
              <summary>Exact in-memory policy, options and data</summary>
              <h3>Application policy</h3>
              <pre>{reply.policy ?? "No request prepared"}</pre>
              <h3>Canonical payload</h3>
              <pre>{reply.payload ?? "No request prepared"}</pre>
              <h3>Closed result schema</h3>
              <pre>{reply.result_schema ?? "No request prepared"}</pre>
            </details>
            <details>
              <summary>Native fixture provenance and protected spans</summary>
              <pre>
                {JSON.stringify(
                  {
                    receipt: reply.receipt,
                    protected_spans: reply.protected_spans,
                    result: reply.result,
                  },
                  null,
                  2,
                )}
              </pre>
            </details>
          </section>
        )}
      </section>
    </details>
  );
}
