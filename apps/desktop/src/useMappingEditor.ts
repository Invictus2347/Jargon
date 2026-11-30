import { useEffect, useRef, useState } from "react";
import type {
  LibraryState,
  MappingDraft,
  MappingPreviewRequest,
  MappingVersion,
} from "./mappingTypes";

/** How an entry of each kind takes effect in a dictation. */
export function activationFor(
  kind: MappingDraft["kind"],
): MappingDraft["activation"] {
  return kind === "phrase"
    ? "inline"
    : kind === "meaning"
      ? "evidence_only"
      : "explicit_whole_utterance";
}

function blankDraft(kind: MappingDraft["kind"]): MappingDraft {
  return {
    label: "",
    aliases: [
      { text: "", caseSensitive: false, allowProtectedWholeSpan: false },
    ],
    kind,
    activation: activationFor(kind),
    body: "",
    domain: null,
    locale: "en",
    scope: "personal",
    source: "personal",
    author: "local user",
    applicability: "",
    positiveExamples: [],
    negativeExamples: [],
    approval: "local",
    enabled: true,
  };
}

/**
 * The editor both the phrase library and code phrases use: one open entry,
 * the library epoch it was read at, the "try it" options, and native
 * operations where a newer one, or leaving the page, supersedes an older one.
 */
export function useMappingEditor<Preview>({
  library,
  busy,
  kind,
  errorText,
}: {
  library: LibraryState | null;
  busy?: boolean;
  /** The kind a new entry starts as. */
  kind: MappingDraft["kind"];
  errorText: (error: unknown) => string;
}) {
  const [selected, setSelected] = useState<MappingVersion | null>(null);
  const [draft, setDraft] = useState<MappingDraft>(() => blankDraft(kind));
  const [epoch, setEpoch] = useState(library?.epoch ?? 0);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [history, setHistory] = useState<MappingVersion[] | null>(null);
  const [input, setInput] = useState("");
  const [domain, setDomain] = useState("");
  const [useMappings, setUseMappings] = useState(true);
  const [literal, setLiteral] = useState(false);
  const [preview, setPreview] = useState<Preview | null>(null);
  const [exampleResults, setExampleResults] = useState<string[]>([]);
  const [editing, setEditing] = useState(false);
  const operation = useRef(0);
  useEffect(
    () => () => {
      operation.current += 1;
    },
    [],
  );
  const disabled = pending || busy || !library;
  const stale =
    selected !== null && library !== null && library.epoch !== epoch;
  function choose(version: MappingVersion | null) {
    operation.current += 1;
    setSelected(version);
    setDraft(version ? structuredClone(version.draft) : blankDraft(kind));
    setEpoch(library?.epoch ?? 0);
    setHistory(null);
    setPreview(null);
    setExampleResults([]);
    setError(null);
    setStatus(null);
    setEditing(true);
  }
  function close() {
    operation.current += 1;
    setSelected(null);
    setDraft(blankDraft(kind));
    setHistory(null);
    setPreview(null);
    setExampleResults([]);
    setEditing(false);
  }
  function change(patch: Partial<MappingDraft>) {
    setDraft((current) => ({ ...current, ...patch }));
    setPreview(null);
    setExampleResults([]);
    setStatus(null);
  }
  /** Runs one native operation; `current()` turns false once a newer one starts. */
  async function perform(action: (current: () => boolean) => Promise<void>) {
    const id = ++operation.current;
    const current = () => id === operation.current;
    setPending(true);
    setError(null);
    setStatus(null);
    try {
      await action(current);
    } catch (e) {
      if (current()) setError(errorText(e));
    } finally {
      if (current()) setPending(false);
    }
  }
  const previewRequest = (text: string): MappingPreviewRequest => ({
    mappingId: selected?.mappingId ?? null,
    draft,
    input: text,
    domain: domain.trim() || null,
    options: { useMappings, literal, protectedRanges: [] },
  });
  return {
    selected,
    setSelected,
    draft,
    setDraft,
    epoch,
    setEpoch,
    error,
    status,
    setStatus,
    history,
    setHistory,
    input,
    setInput,
    domain,
    setDomain,
    useMappings,
    setUseMappings,
    literal,
    setLiteral,
    preview,
    setPreview,
    exampleResults,
    setExampleResults,
    editing,
    setEditing,
    disabled,
    stale,
    choose,
    close,
    change,
    perform,
    previewRequest,
    blank: () => blankDraft(kind),
  };
}
