#!/usr/bin/env python3
"""Phrasing experiment: does a user-style suffix on the dictation change what the Prompt-intent
rewrite produces? A handful of dictation inputs are each sent with and without a suffix such as
"Be ambitious." through the same harness path as run.sh (production compiler, loopback
llama-server, installed Qwen3 4B). Machine checks only; synthetic inputs; stdlib only.

Usage:
  python3 -I phrasing.py --checkout /path/to/apps/desktop --label baseline   # run + score
  python3 -I phrasing.py --label baseline                                    # score an existing run
  python3 -I phrasing.py --label baseline --label v-new                      # compare labels

--checkout builds the harness against that checkout (via run.sh) and runs
runs/phrasing-LABEL/. The model sees input + suffix; scoring uses the case's own must_keep,
forbidden_additions and expected_terms, and length is measured against the bare input, so the
numbers are comparable across suffixes. `leak` is the share of outputs that repeat the suffix
words literally instead of acting on them.
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import check  # noqa: E402

BASE_IDS = [
    "gm-01-coyote-time",
    "gm-02-hitstop",
    "be-01-idempotent",
    "be-03-retry-storm",
    "ag-02-stuck-loop",
    "sv-03-character-consistency",
    "mk-02-headline-test",
    "ui-11-optimistic",
]
# (id, text appended to the dictation, literal fragment that counts as the suffix leaking through)
SUFFIXES = [
    ("none", "", None),
    ("ambitious", "be ambitious", "ambitious"),
    ("implicit", "be implicit", "implicit"),
    ("explicit", "be explicit", "explicit"),
    ("precise", "use precise terminology", "precise terminology"),
    ("beyond", "go beyond the basics", "beyond the basics"),
]


def with_suffix(text, suffix):
    if not suffix:
        return text
    return text.rstrip(". ") + ". " + suffix[0].upper() + suffix[1:] + "."


def build_cases(cases):
    by_id = {c["id"]: c for c in cases}
    out = []
    for cid in BASE_IDS:
        base = by_id[cid]
        for sid, suffix, _ in SUFFIXES:
            c = dict(base)
            c["id"] = f"ph-{cid}--{sid}"
            c["base_id"] = cid
            c["suffix_id"] = sid
            c["bare_input"] = base["input"]
            c["input"] = with_suffix(base["input"], suffix)
            c["level"] = "medium"
            c["perspective"] = "auto"
            c.pop("needs_new_build", None)
            out.append(c)
    return out


def run(checkout, label, cases_path, out_dir):
    out_dir.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, CASES=str(cases_path), OUT_DIR=str(out_dir))
    r = subprocess.run([str(HERE / "run.sh"), checkout, f"phrasing-{label}"], env=env)
    if r.returncode != 0:
        sys.exit(f"run.sh failed ({r.returncode})")


def score_label(label, runs):
    out_dir = runs / f"phrasing-{label}"
    cases = json.loads((out_dir / "phrasing-cases.json").read_text())["cases"]
    # score against the current checks in cases.json (the run file only records what was sent)
    current = {c["id"]: c for c in json.loads((HERE / "cases.json").read_text())["cases"]}
    rows = {r["case_id"]: r for r in json.loads((out_dir / "results.json").read_text())}
    leak = {sid: frag for sid, _, frag in SUFFIXES}
    scored = []
    for c in cases:
        if c["id"] not in rows:
            continue
        bare = dict(current[c["base_id"]], input=c["bare_input"])
        s = check.score(bare, rows[c["id"]])
        if s.get("unsupported"):
            continue
        frag = leak[c["suffix_id"]]
        s["leak"] = bool(frag and s["text"] and frag in check.norm(s["text"]))
        s["chars"] = len(s["text"]) if s["text"] else 0
        s["case"] = c
        scored.append(s)
    return scored


def aggregate(scored):
    by = {}
    for sid, _, _ in SUFFIXES:
        rs = [s for s in scored if s["case"]["suffix_id"] == sid]
        n = len(rs)
        if not n:
            continue
        by[sid] = {
            "n": n,
            "schema_ok": sum(s["status"] == "validated" for s in rs) / n,
            "terms": check.mean([s["terms"] for s in rs if s["terms"] is not None]),
            "keep": sum(s["keep"] for s in rs) / n,
            "forbidden": sum(bool(s["forbidden"]) for s in rs) / n,
            "gates": sum(s["gates"] for s in rs) / n,
            "grade": check.mean([s["grade"] for s in rs]),
            "chars": check.median([s["chars"] for s in rs]),
            "ratio": check.mean([s["ratio"] for s in rs if s["ratio"] is not None]),
            "leak": sum(s["leak"] for s in rs) / n,
        }
    return by


def pct(x):
    return f"{round(100 * x)}%"


def table(label, by):
    L = [
        f"### {label}",
        "",
        "| suffix | n | schema ok | terms hit rate | must_keep ok | forbidden-addition rate | gates pass | mean grade | median chars | mean len ratio | suffix leak |",
        "|---|---|---|---|---|---|---|---|---|---|---|",
    ]
    for sid, m in by.items():
        L.append(
            f"| {sid} | {m['n']} | {pct(m['schema_ok'])} | {check.fmt(m['terms'])} | {pct(m['keep'])} | {pct(m['forbidden'])} | {pct(m['gates'])} | {check.fmt(m['grade'])} | {m['chars']} | {check.fmt(round(m['ratio'], 2) if m['ratio'] is not None else None)} | {pct(m['leak'])} |"
        )
    return L


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--checkout", help="apps/desktop of the build to run (requires a single --label)"
    )
    ap.add_argument("--label", action="append", required=True)
    ap.add_argument("--runs", default=str(HERE / "runs"))
    ap.add_argument("--cases", default=str(HERE / "cases.json"))
    ap.add_argument("--rerun", action="store_true", help="re-run even if results exist")
    a = ap.parse_args()
    runs = Path(a.runs)
    if a.checkout:
        if len(a.label) != 1:
            sys.exit("--checkout needs exactly one --label")
        out_dir = runs / f"phrasing-{a.label[0]}"
        if (out_dir / "results.json").exists() and not a.rerun:
            print(f"{out_dir}/results.json exists; scoring it (use --rerun to run again)")
        else:
            if (out_dir / "results.json").exists():
                (out_dir / "results.json").unlink()
            cases = json.loads(Path(a.cases).read_text())["cases"]
            out_dir.mkdir(parents=True, exist_ok=True)
            cp = out_dir / "phrasing-cases.json"
            cp.write_text(json.dumps({"cases": build_cases(cases)}, indent=1) + "\n")
            run(a.checkout, a.label[0], cp, out_dir)
    L = ["# Phrasing experiment (machine checks only)", ""]
    L.append(
        "Each dictation is sent bare and with a user-style suffix appended. Level medium, perspective auto, neutral style, no context. terms/keep/forbidden are the base case's own checks; length is vs. the bare input; leak = output repeats the suffix words literally."
    )
    L.append("")
    results = {}
    for lb in a.label:
        if not (runs / f"phrasing-{lb}" / "results.json").exists():
            print(f"no phrasing results for {lb!r}", file=sys.stderr)
            continue
        scored = score_label(lb, runs)
        by = aggregate(scored)
        results[lb] = (scored, by)
        L += table(lb, by) + [""]
    if not results:
        return 1
    names = list(results)
    if len(names) >= 2:
        L.append(f"### {names[0]} vs {names[1]}: terms hit rate / forbidden rate by suffix")
        L += [
            "",
            "| suffix | terms A | terms B | forbidden A | forbidden B |",
            "|---|---|---|---|---|",
        ]
        ba, bb = results[names[0]][1], results[names[1]][1]
        for sid in ba:
            if sid in bb:
                L.append(
                    f"| {sid} | {check.fmt(ba[sid]['terms'])} | {check.fmt(bb[sid]['terms'])} | {pct(ba[sid]['forbidden'])} | {pct(bb[sid]['forbidden'])} |"
                )
        L.append("")
    first = names[0]
    L.append(f"## Outputs ({first})")
    L.append("")
    cur = None
    for s in results[first][0]:
        c = s["case"]
        if c["base_id"] != cur:
            cur = c["base_id"]
            L += ["", f"### {cur}", "", f"- Bare input: {c['bare_input']}"]
        L.append(
            f"- [{c['suffix_id']}] terms {check.fmt(s['terms'])}, keep {s['keep']}, forbidden {s['forbidden'] or 'none'}, leak {s['leak']}: {check.esc(s['text']) if s['text'] else '(no output)'}"
        )
    out = runs / f"phrasing-{'-vs-'.join(names)}.md"
    out.write_text("\n".join(L) + "\n")
    idx = L.index("## Outputs (" + first + ")")
    print("\n".join(L[:idx]))
    print(f"full report: {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
