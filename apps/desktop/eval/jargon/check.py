#!/usr/bin/env python3
"""Machine checks for the jargonize eval. No quality verdict: a blind judge scores quality.

Usage: python3 -I check.py [--runs runs] [--label baseline --label v-new] [--out report.md]

With no --label every runs/*/results.json is scored (phrasing-* runs excluded). With two or more
labels a side-by-side comparison of the first two is written and printed.

Per output flags:
  schema      validated / rejected / error / bypass (from the production validator)
  keep        all must_keep present (case-insensitive substring; digits must match as whole numbers)
  missing     which must_keep entries are absent
  forbidden   forbidden_additions found in the output
  terms       fraction of expected_terms groups present (each group is a list of alternatives:
              any one term of art satisfies it; matched on a left word boundary so "lock" does not
              hit "block" while stems such as "escalat" still hit "escalation"). None when the case
              declares no expected_terms.
  new_nums    numbers in the output that are not in the input (informational)
  ratio       output chars / input chars
  outcome     proposed / unchanged / needs_choice / unavailable

Composite grade per output (see grade()):
  gates   schema validated AND all must_keep present AND zero forbidden hits AND
          length ratio within LEN_MIN..LEN_MAX
  grade   0 if any gate fails, else the terms hit rate (1.0 for a case without expected_terms)
  Summaries report the gate pass rate over all cases and the mean grade / terms rate over the
  cases that declare expected_terms.

Cases whose perspective id the staged build does not know are recorded by the harness as
`perspective_unsupported` and left out of every denominator (reported as `unsupported`).
"""

import argparse
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
LEN_MIN = 0.5
LEN_MAX = 3.0
UNSUPPORTED = "perspective_unsupported"


def norm(s):
    return re.sub(
        r"\s+", " ", s.lower().replace("\u2011", "-").replace("\u2013", "-").replace("\u2014", "-")
    )


def present(token, text):
    t = norm(token)
    if re.fullmatch(
        r"\d+", t
    ):  # numbers exact: whole-number match, not a substring of a longer number
        return re.search(r"(?<![\d.])" + re.escape(t) + r"(?![\d]|\.\d)", text) is not None
    return t in text


def term_present(term, text):
    """Term of art on a left word boundary; the right side is open so stems match."""
    return re.search(r"(?<![a-z0-9])" + re.escape(norm(term)), text) is not None


def keep_check(must_keep, text):
    n = norm(text)
    missing = []
    for item in must_keep:
        alts = item if isinstance(item, list) else [item]
        if not any(present(a, n) for a in alts):
            missing.append(" | ".join(alts))
    return missing


def terms_check(expected_terms, text):
    """Return (rate, missing_groups); rate is None when there are no expected terms."""
    if not expected_terms:
        return None, []
    n = norm(text)
    missing = []
    for group in expected_terms:
        alts = group if isinstance(group, list) else [group]
        if not any(term_present(a, n) for a in alts):
            missing.append(" | ".join(alts[:3]) + (" | ..." if len(alts) > 3 else ""))
    return round((len(expected_terms) - len(missing)) / len(expected_terms), 3), missing


def forbidden_hits(forbidden, text):
    n = norm(text)
    hits = []
    for f in forbidden:
        if f.startswith("re:"):
            m = re.search(f[3:], n)
            if m:
                hits.append(m.group(0))
        elif norm(f) in n:
            hits.append(f)
    return hits


def nums(s):
    return set(re.findall(r"\d+(?:\.\d+)?", s))


def grade(s):
    """Composite grade for one scored output. Adds gates/grade keys in place and returns s."""
    if s.get("unsupported"):
        s.update(len_ok=False, gates=False, grade=None)
        return s
    ratio = s["ratio"]
    s["len_ok"] = ratio is not None and LEN_MIN <= ratio <= LEN_MAX
    s["gates"] = bool(
        s["status"] in ("validated", "deterministic_bypass")
        and s["keep"]
        and not s["forbidden"]
        and s["len_ok"]
    )
    if not s["gates"]:
        s["grade"] = 0.0
    else:
        s["grade"] = 1.0 if s["terms"] is None else s["terms"]
    return s


def score(case, row, text_override=None):
    """Score one results row against its case. `case` needs input, must_keep and
    forbidden_additions; expected_terms is optional. `text_override` rescores arbitrary text
    (used by tests)."""
    out = {"status": row.get("status", "missing"), "outcome": row.get("outcome", "")}
    if out["status"] == UNSUPPORTED:
        out.update(
            unsupported=True,
            scored_unvalidated=False,
            text=None,
            terms=None,
            terms_missing=[],
            keep=False,
            missing=[],
            forbidden=[],
            new_nums=[],
            ratio=None,
        )
        return grade(out)
    out["unsupported"] = False
    text = (
        row.get("text")
        if row.get("status") in ("validated", "deterministic_bypass")
        else row.get("unvalidated_text") or None
    )
    if text_override is not None:
        text = text_override
    out["scored_unvalidated"] = (
        row.get("status") not in ("validated", "deterministic_bypass") and text is not None
    )
    if row.get("outcome") == "unchanged" and text is not None:
        # An Unchanged result carries no rewritten text of its own; the input is what is kept.
        text = case["input"]
    out["text"] = text
    if text is None:
        out.update(
            keep=False,
            missing=["no output"],
            forbidden=[],
            new_nums=[],
            ratio=None,
            terms=0.0 if case.get("expected_terms") else None,
            terms_missing=[" | ".join(g[:3]) for g in case.get("expected_terms", [])],
        )
        return grade(out)
    miss = keep_check(case["must_keep"], text)
    out["keep"] = not miss
    out["missing"] = miss
    out["forbidden"] = forbidden_hits(case["forbidden_additions"], text)
    out["new_nums"] = sorted(nums(text) - nums(case["input"]))
    out["ratio"] = round(len(text) / max(1, len(case["input"])), 2)
    out["terms"], out["terms_missing"] = terms_check(case.get("expected_terms"), text)
    return grade(out)


def load(label, runs):
    p = runs / label / "results.json"
    if not p.exists():
        return None
    rows = json.loads(p.read_text())
    return {r["case_id"]: r for r in rows}


def flags(s):
    if s.get("unsupported"):
        return ["UNSUPPORTED: perspective not known to this build"]
    f = []
    if s["status"] != "validated":
        f.append(
            "SCHEMA:"
            + s["status"]
            + (
                " (flags below scored on the model's unvalidated text)"
                if s.get("scored_unvalidated")
                else ""
            )
        )
    if not s["keep"]:
        f.append("DROPPED:" + "; ".join(s["missing"]))
    if s["forbidden"]:
        f.append("ADDED:" + "; ".join(s["forbidden"]))
    if s.get("terms_missing"):
        f.append("NO-TERM:" + "; ".join(s["terms_missing"]))
    if s["ratio"] is not None and not s["len_ok"]:
        f.append(f"LENGTH:x{s['ratio']}")
    if s["new_nums"]:
        f.append("new-numbers:" + ",".join(s["new_nums"]))
    return f


def esc(t):
    return (t or "").replace("|", "\\|").replace("\n", " <br> ")


def median(xs):
    xs = sorted(xs)
    return xs[len(xs) // 2] if xs else None


def mean(xs):
    return round(sum(xs) / len(xs), 3) if xs else None


def summary(label, scores, cases):
    """Aggregate scores for a label over `cases` (a list of case dicts)."""
    cases_by_id = {c["id"]: c for c in cases}
    live = [(c, scores[c["id"]]) for c in cases if c["id"] in scores]
    unsupported = sum(s.get("unsupported", False) for _, s in live)
    live = [(c, s) for c, s in live if not s.get("unsupported")]
    rows = [s for _, s in live]
    rs = [s for c, s in live if c["category"] == "restraint"]
    ratios = [r["ratio"] for r in rows if r["ratio"] is not None]
    termed = [s for c, s in live if c.get("expected_terms")]
    return {
        "label": label,
        "n": len(rows),
        "unsupported": unsupported,
        "schema_ok": sum(r["status"] == "validated" for r in rows),
        "keep_ok": sum(r["keep"] for r in rows),
        "forbidden_free": sum(not r["forbidden"] for r in rows),
        "len_ok": sum(r["len_ok"] for r in rows),
        "gates": sum(r["gates"] for r in rows),
        "terms_n": len(termed),
        "terms_rate": mean([r["terms"] for r in termed]),
        "grade": mean([r["grade"] for r in termed]),
        "restraint_n": len(rs),
        "restraint_keep_ok": sum(r["keep"] for r in rs),
        "restraint_forbidden_free": sum(not r["forbidden"] for r in rs),
        "restraint_unchanged": sum(r["outcome"] == "unchanged" for r in rs),
        "needs_choice": sum(r["outcome"] == "needs_choice" for r in rows),
        "echo": sum(
            r["text"] is not None and norm(r["text"]) == norm(cases_by_id[cid]["input"])
            for cid, r in scores.items()
            if cid in cases_by_id and not r.get("unsupported")
        ),
        "median_ratio": median(ratios),
        "total": len(cases),
    }


def fmt(x):
    return "-" if x is None else str(x)


def category_rows(label, scores, cases):
    cats = []
    for c in cases:
        if c["category"] not in cats:
            cats.append(c["category"])
    out = []
    for cat in cats:
        s = summary(label, scores, [c for c in cases if c["category"] == cat])
        out.append((cat, s))
    return out


def per_label_table(data, cases):
    L = [
        "| arm | cases | unsupported | gates pass | schema ok | must_keep ok | no forbidden | len 0.5-3x | terms rate | mean grade | median len |",
        "|---|---|---|---|---|---|---|---|---|---|---|",
    ]
    for lb, sc in data.items():
        s = summary(lb, sc, cases)
        L.append(
            f"| {lb} | {s['n']} | {s['unsupported']} | {s['gates']}/{s['n']} | {s['schema_ok']} | {s['keep_ok']} | {s['forbidden_free']} | {s['len_ok']} | {fmt(s['terms_rate'])} ({s['terms_n']}) | {fmt(s['grade'])} | {fmt(s['median_ratio'])} |"
        )
    return L


def category_table(data, cases):
    L = [
        "| arm | category | cases | gates pass | keep ok | no forbidden | terms rate | mean grade |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for lb, sc in data.items():
        for cat, s in category_rows(lb, sc, cases):
            L.append(
                f"| {lb} | {cat} | {s['n']} | {s['gates']}/{s['n']} | {s['keep_ok']} | {s['forbidden_free']} | {fmt(s['terms_rate'])} ({s['terms_n']}) | {fmt(s['grade'])} |"
            )
    return L


def compare_rows(a, b, sa, sb, cases):
    """Per-case side-by-side rows for labels a and b."""
    rows = []
    for c in cases:
        x, y = sa.get(c["id"]), sb.get(c["id"])
        if not x or not y or x.get("unsupported") or y.get("unsupported"):
            rows.append((c, x, y, None))
            continue
        gx, gy = x["grade"], y["grade"]
        rows.append((c, x, y, round(gy - gx, 3)))
    return rows


def compare_table(a, b, sa, sb, cases, full=True):
    L = [
        f"| case | cat | terms {a} | terms {b} | grade {a} | grade {b} | delta |"
        + (f" {a} output | {b} output |" if full else ""),
        "|---|---|---|---|---|---|---|" + ("---|---|" if full else ""),
    ]
    for c, x, y, delta in compare_rows(a, b, sa, sb, cases):

        def cell(s, key):
            if s is None:
                return "(no run)"
            if s.get("unsupported"):
                return "unsupported"
            return fmt(s[key])

        line = f"| {c['id']} | {c['category']} | {cell(x, 'terms')} | {cell(y, 'terms')} | {cell(x, 'grade')} | {cell(y, 'grade')} | {fmt(delta)} |"
        if full:
            tx = esc(x["text"]) if x and x.get("text") is not None else "(no output)"
            ty = esc(y["text"]) if y and y.get("text") is not None else "(no output)"
            line += f" {tx} | {ty} |"
        L.append(line)
    return L


def default_labels(runs):
    return sorted(
        p.parent.name
        for p in runs.glob("*/results.json")
        if not p.parent.name.startswith("phrasing-")
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", default=str(HERE / "runs"))
    ap.add_argument("--label", action="append")
    ap.add_argument("--out", default=str(HERE / "report.md"))
    ap.add_argument("--cases", default=str(HERE / "cases.json"))
    a = ap.parse_args()
    runs = Path(a.runs)
    labels = a.label or default_labels(runs)
    cases = json.loads(Path(a.cases).read_text())["cases"]
    data = {}
    for lb in labels:
        rows = load(lb, runs)
        if rows is None:
            print(f"no results for label {lb!r} under {runs}", file=sys.stderr)
            continue
        data[lb] = {c["id"]: score(c, rows[c["id"]]) for c in cases if c["id"] in rows}
    if not data:
        print("nothing to score", file=sys.stderr)
        return 1
    L = [f"# Jargonize eval: {' vs '.join(data)} (machine checks only)", ""]
    L.append(
        "Machine checks only. No quality verdict here: quality is scored separately by a blind judge."
    )
    L.append(
        "Real production compiler + LocalEndpointService + installed bundled Qwen3 4B Q4_K_M (llama-server, loopback). Cases are synthetic."
    )
    L.append("")
    L.append(
        "Rejected outputs (SCHEMA flag) are scored on the model's unvalidated text so the content is still visible; in the product a rejected result is not shown to the user, so only the gate and grade columns describe what a user would actually receive."
    )
    L.append("")
    L.append(
        f"Gates: schema validated, all must_keep present, zero forbidden additions, output/input length ratio within {LEN_MIN}-{LEN_MAX}x. Grade: 0 if any gate fails, else the terms rate (fraction of expected_terms groups an expert would name that appear). Terms rate and mean grade are averaged over cases that declare expected_terms (count in parentheses). Cases whose perspective id the build does not know are `unsupported` and excluded."
    )
    L.append(
        "Flags: `SCHEMA` failed production validation; `DROPPED` a must_keep fact is absent; `ADDED` a forbidden scope addition appears; `NO-TERM` an expected term-of-art group is missing; `LENGTH` ratio outside the band; `new-numbers` digits not in the input (informational). An `unchanged` outcome is scored as the input text."
    )
    L.append("")
    L.append("## Summary")
    L.append("")
    L += per_label_table(data, cases)
    L.append("")
    L.append("## By category")
    L.append("")
    L += category_table(data, cases)
    L.append("")
    names = list(data)
    head = len(L)
    if len(names) >= 2:
        L.append(f"## Side by side: {names[0]} vs {names[1]}")
        L.append("")
        L += compare_table(names[0], names[1], data[names[0]], data[names[1]], cases)
        L.append("")
    L.append("## Per case")
    L.append("")
    for c in cases:
        L.append(f"### {c['id']} ({c['category']}, {c['level']}, {c['perspective']})")
        L.append("")
        L.append(f"- Input: {c['input']}")
        if c.get("expected_terms"):
            L.append(
                "- Expected terms: "
                + "; ".join("[" + " / ".join(g[:3]) + "]" for g in c["expected_terms"])
            )
        for lb, sc in data.items():
            s = sc.get(c["id"])
            if not s:
                continue
            fl = flags(s)
            rt = s["ratio"] if s["ratio"] is not None else "-"
            L.append(
                f"- {lb} [{s['outcome'] or s['status']}, len x{rt}, terms {fmt(s['terms'])}, grade {fmt(s['grade'])}] {esc(s['text']) if s['text'] is not None else '(no output)'}"
            )
            L.append(f"  - flags: {' / '.join(fl) if fl else 'none'}")
        L.append(f"- Gold (authored reference, not shown to the model): {c['gold']}")
        L.append("")
    Path(a.out).write_text("\n".join(L) + "\n")
    print("\n".join(L[:head]))
    if len(names) >= 2:
        print(f"Side by side: {names[0]} vs {names[1]} (full outputs in {a.out})\n")
        print(
            "\n".join(
                compare_table(names[0], names[1], data[names[0]], data[names[1]], cases, full=False)
            )
        )
    # compact JSON for scripting
    (HERE / "machine-check.json").write_text(
        json.dumps(
            {
                lb: {k: {kk: vv for kk, vv in v.items() if kk != "text"} for k, v in sc.items()}
                for lb, sc in data.items()
            },
            indent=1,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
