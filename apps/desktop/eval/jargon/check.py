#!/usr/bin/env python3
"""Machine checks for the jargonize eval. No quality verdict: a blind judge scores quality.

Usage: python3 -I check.py [--runs runs] [--label v4 --label v5] [--out report.md]

Per output flags:
  schema      validated / rejected / error / bypass (from the production validator)
  keep        all must_keep present (case-insensitive substring; digits must match as whole numbers)
  missing     which must_keep entries are absent
  forbidden   forbidden_additions found in the output
  new_nums    numbers in the output that are not in the input (informational)
  len         output chars / input chars
  outcome     proposed / unchanged / needs_choice / unavailable
"""

import argparse
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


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


def keep_check(must_keep, text):
    n = norm(text)
    missing = []
    for item in must_keep:
        alts = item if isinstance(item, list) else [item]
        if not any(present(a, n) for a in alts):
            missing.append(" | ".join(alts))
    return missing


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


def score(case, row):
    out = {"status": row.get("status", "missing"), "outcome": row.get("outcome", "")}
    text = (
        row.get("text")
        if row.get("status") in ("validated", "deterministic_bypass")
        else row.get("unvalidated_text") or None
    )
    out["scored_unvalidated"] = (
        row.get("status") not in ("validated", "deterministic_bypass") and text is not None
    )
    if row.get("outcome") == "unchanged" and text is not None:
        # An Unchanged result carries no rewritten text of its own; the input is what is kept.
        text = case["input"]
    out["text"] = text
    if text is None:
        out.update(keep=False, missing=["no output"], forbidden=[], new_nums=[], ratio=None)
        return out
    miss = keep_check(case["must_keep"], text)
    out["keep"] = not miss
    out["missing"] = miss
    out["forbidden"] = forbidden_hits(case["forbidden_additions"], text)
    out["new_nums"] = sorted(nums(text) - nums(case["input"]))
    out["ratio"] = round(len(text) / max(1, len(case["input"])), 2)
    return out


def load(label, runs):
    p = runs / label / "results.json"
    if not p.exists():
        return None
    rows = json.loads(p.read_text())
    return {r["case_id"]: r for r in rows}


def flags(s):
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
    if s["new_nums"]:
        f.append("new-numbers:" + ",".join(s["new_nums"]))
    return f


def esc(t):
    return (t or "").replace("|", "\\|").replace("\n", " <br> ")


def summary(label, scores, cases):
    cases_by_id = {c["id"]: c for c in cases}
    n = len(cases)
    rows = [scores[c["id"]] for c in cases if c["id"] in scores]
    rs = [scores[c["id"]] for c in cases if c["category"] == "restraint" and c["id"] in scores]
    ratios = [r["ratio"] for r in rows if r["ratio"] is not None]
    return {
        "label": label,
        "n": len(rows),
        "schema_ok": sum(r["status"] == "validated" for r in rows),
        "keep_ok": sum(r["keep"] for r in rows),
        "forbidden_free": sum(not r["forbidden"] for r in rows),
        "restraint_n": len(rs),
        "restraint_keep_ok": sum(r["keep"] for r in rs),
        "restraint_forbidden_free": sum(not r["forbidden"] for r in rs),
        "restraint_unchanged": sum(r["outcome"] == "unchanged" for r in rs),
        "needs_choice": sum(r["outcome"] == "needs_choice" for r in rows),
        "clean": sum(r["status"] == "validated" and r["keep"] and not r["forbidden"] for r in rows),
        "echo": sum(
            r["text"] is not None and norm(r["text"]) == norm(cases_by_id[cid]["input"])
            for cid, r in scores.items()
        ),
        "median_ratio": sorted(ratios)[len(ratios) // 2] if ratios else None,
        "total": n,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--runs", default=str(HERE / "runs"))
    ap.add_argument("--label", action="append")
    ap.add_argument("--out", default=str(HERE / "report.md"))
    a = ap.parse_args()
    runs = Path(a.runs)
    labels = a.label or ["v4", "v5"]
    cases = json.loads((HERE / "cases.json").read_text())["cases"]
    data = {}
    for lb in labels:
        rows = load(lb, runs)
        if rows is not None:
            data[lb] = {c["id"]: score(c, rows[c["id"]]) for c in cases if c["id"] in rows}
    L = ["# Jargonize eval: v4 vs v5 (machine checks only)", ""]
    L.append(
        "Machine checks only. No quality verdict here: quality is scored separately by a blind judge."
    )
    L.append(
        "Real production compiler + LocalEndpointService + installed bundled Qwen3 4B Q4_K_M (llama-server, loopback). Cases are synthetic."
    )
    L.append("")
    L.append(
        "Rejected outputs (SCHEMA flag) are scored on the model's unvalidated text so the content is still visible; in the product a rejected result is not shown to the user, so only the `schema ok` and `clean` columns describe what a user would actually receive."
    )
    L.append("")
    L.append(
        "Flags: `SCHEMA` result failed production validation; `DROPPED` a must_keep fact/number/negation is absent; `ADDED` a forbidden scope addition appears; `new-numbers` digits in the output not present in the input (informational). An `unchanged` outcome is scored as the input text."
    )
    L.append("")
    L.append("## Summary")
    L.append("")
    L.append(
        "| arm | cases | schema ok | must_keep ok | no forbidden additions | clean (schema ok + keep + no additions) | output equals input | restraint keep ok | restraint no additions | restraint unchanged | needs_choice | median len ratio |"
    )
    L.append("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for lb, sc in data.items():
        s = summary(lb, sc, cases)
        L.append(
            f"| {lb} | {s['n']}/{s['total']} | {s['schema_ok']} | {s['keep_ok']} | {s['forbidden_free']} | {s['clean']} | {s['echo']} | {s['restraint_keep_ok']}/{s['restraint_n']} | {s['restraint_forbidden_free']}/{s['restraint_n']} | {s['restraint_unchanged']}/{s['restraint_n']} | {s['needs_choice']} | {s['median_ratio']} |"
        )
    L.append("")
    L.append("## Per case")
    L.append("")
    for c in cases:
        L.append(f"### {c['id']} ({c['category']}, {c['level']}, {c['perspective']})")
        L.append("")
        L.append(f"- Input: {c['input']}")
        for lb, sc in data.items():
            s = sc.get(c["id"])
            if not s:
                continue
            fl = flags(s)
            rt = s["ratio"] if s["ratio"] is not None else "-"
            L.append(
                f"- {lb} [{s['outcome'] or s['status']}, len x{rt}] {esc(s['text']) if s['text'] is not None else '(no output)'}"
            )
            L.append(f"  - flags: {' / '.join(fl) if fl else 'none'}")
        L.append(f"- Gold (authored reference, not shown to the model): {c['gold']}")
        L.append("")
    Path(a.out).write_text("\n".join(L) + "\n")
    print("\n".join(L[: 8 + 2 * len(data) + 4]))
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


if __name__ == "__main__":
    sys.exit(main())
