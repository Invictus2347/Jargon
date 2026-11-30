interface RevisionSpan {
  kind: "same" | "added" | "removed";
  text: string;
}
interface RevisionDiff {
  mode: "spans" | "static";
  spans: RevisionSpan[];
  reason?: "length" | "complexity" | "segmentation";
}
const MAX_DIFF_CHARACTERS = 2000;
const MAX_DIFF_SPANS = 120;

// Local type keeps ES2021 host builds compatible while capability checking WebKit.
interface SegmenterConstructor {
  new (
    locale: string,
    options: { granularity: "grapheme" },
  ): {
    segment(text: string): Iterable<{ segment: string }>;
  };
}
function graphemes(text: string): string[] | null {
  const Segmenter = (Intl as typeof Intl & { Segmenter?: SegmenterConstructor })
    .Segmenter;
  if (!Segmenter) return null;
  return Array.from(
    new Segmenter("en", { granularity: "grapheme" }).segment(text),
    (x) => x.segment,
  );
}

/** Bounded, deterministic LCS over complete Unicode graphemes; no invented text. */
export function diffRevision(before: string, after: string): RevisionDiff {
  if (before.length > MAX_DIFF_CHARACTERS || after.length > MAX_DIFF_CHARACTERS)
    return { mode: "static", spans: [], reason: "length" };
  if (before === after)
    return { mode: "spans", spans: [{ kind: "same", text: after }] };
  const a = graphemes(before),
    b = graphemes(after);
  if (!a || !b) return { mode: "static", spans: [], reason: "segmentation" };
  const width = b.length + 1;
  const table = new Uint16Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      table[i * width + j] =
        a[i] === b[j]
          ? table[(i + 1) * width + j + 1] + 1
          : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
  const spans: RevisionSpan[] = [];
  const add = (kind: RevisionSpan["kind"], text: string) => {
    const last = spans[spans.length - 1];
    if (last?.kind === kind) last.text += text;
    else spans.push({ kind, text });
  };
  let i = 0,
    j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      add("same", b[j++]);
      i++;
    } else if (
      i < a.length &&
      (j === b.length || table[(i + 1) * width + j] >= table[i * width + j + 1])
    ) {
      add("removed", a[i++]);
    } else add("added", b[j++]);
    if (spans.length > MAX_DIFF_SPANS)
      return { mode: "static", spans: [], reason: "complexity" };
  }
  return { mode: "spans", spans };
}
