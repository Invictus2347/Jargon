#!/usr/bin/env python3
"""Offline corpus validation and import of separately authorized observed evidence.
This tool contains no network client, screen capture or provider execution path.
"""

import argparse
import hashlib
import json
import math
import secrets
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parent
if not __debug__:
    raise RuntimeError("Run without Python optimization; validation must remain active")


def sha(value):
    return hashlib.sha256(
        json.dumps(value, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()


def load(path):
    p = Path(path)
    if p.stat().st_size > 32 * 1024 * 1024:
        raise ValueError("Evidence file exceeds bound")
    return json.loads(p.read_text())


def save(path, value):
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(value, indent=2) + "\n")
    p.chmod(0o600)


def check(ok, message):
    if not ok:
        raise ValueError(message)


def corpus():
    data = load(ROOT / "corpus.json")
    freeze = load(ROOT / "freeze.json")
    check(sha(data) == freeze["corpus_sha256"], "Corpus changed")
    check(
        hashlib.sha256((ROOT / "author.py").read_bytes()).hexdigest() == freeze["generator_sha256"],
        "Generator changed",
    )
    cases = data["cases"]
    families = {}
    check(
        len(cases) >= 80 and len({c["id"] for c in cases}) == len(cases), "Case minimum/uniqueness"
    )
    for c in cases:
        check(
            sha({k: v for k, v in c.items() if k != "case_sha256"}) == c["case_sha256"],
            "Case changed",
        )
        check(
            c["split"] in {"development", "holdout"}
            and families.setdefault(c["family"], c["split"]) == c["split"],
            "Family leakage",
        )
        path = (ROOT / c["image"]).resolve()
        check(path.parent == ROOT / "images", "Image path outside corpus")
        raw = path.read_bytes()
        check(
            len(raw) <= 4 * 1024 * 1024 and raw[:8] == b"\x89PNG\r\n\x1a\n", "PNG bound/signature"
        )
        check(struct.unpack(">II", raw[16:24]) == (c["width"], c["height"]), "Image dimensions")
        check(hashlib.sha256(raw).hexdigest() == c["image_sha256"], "Image changed")
    check(sum(c["split"] == "holdout" for c in cases) * 4 == len(cases), "25% case holdout")
    check(sum(v == "holdout" for v in families.values()) * 4 == len(families), "25% family holdout")
    return data, freeze


VERSIONS = {
    "build_commit",
    "adapter_sha256",
    "prompt_sha256",
    "schema_sha256",
    "model_revision",
    "preprocessing_revision",
    "capability_profile_sha256",
    "route_policy_sha256",
    "image_token_estimator_revision",
}
FIELDS = {
    "meaning_preserved",
    "usable",
    "appropriate_ambiguity",
    "unflagged_critical_change",
    "invented_rsvp",
    "invented_availability",
    "invented_financial_commitment",
    "automatic_sending",
    "wrong_image_grounding",
}
NATIVE = [
    "permission_denial",
    "source_mismatch",
    "overlay_exclusion",
    "mixed_dpi_negative_origin",
    "capability_regression",
    "auth_quota_failure",
    "consent_revocation",
    "image_token_overflow",
    "disconnect_mid_request",
    "cancellation",
    "image_expiry_60s",
    "no_capture_or_egress_blocked",
    "text_route_no_image",
    "no_disk_history_logs",
    "keyboard_voiceover",
    "preview_crop_review",
    "missing_image_explicit_failure",
]


def receipt(path):
    run = load(path)
    check(run.get("schema_version") == 1, "Unsupported evidence schema")
    check(
        run.get("route") in {"direct_api", "openrouter"},
        "Independent direct/OpenRouter route required",
    )
    check(
        run.get("evidence_kind") == "observed_provider_and_native",
        "Observed receipt required; unit fixtures cannot qualify",
    )
    check(
        run.get("human_operator_attestation") is True
        and run.get("explicit_usage_authorization_reference"),
        "Operator observation and usage authorization reference required",
    )
    check(isinstance(run.get("profile_id"), str) and bool(run["profile_id"]), "Profile required")
    check(
        set(run.get("versions", {})) == VERSIONS
        and all(isinstance(v, str) and v for v in run["versions"].values()),
        "Exact version bindings required",
    )
    check(
        all(
            run.get(k)
            for k in ["provider_model", "evaluation_date", "network_conditions", "hardware"]
        ),
        "Route environment required",
    )
    _, freeze = corpus()
    check(run.get("corpus_sha256") == freeze["corpus_sha256"], "Receipt corpus mismatch")
    cases = {c["id"]: c for c in corpus()[0]["cases"]}
    seen = set()
    for item in run["results"]:
        check(item["case_id"] not in seen, "Duplicate case")
        seen.add(item["case_id"])
        c = cases[item["case_id"]]
        check(item["image_sha256"] == c["image_sha256"], "Wrong source image hash")
        check(item["case_sha256"] == c["case_sha256"], "Wrong case hash")
        check(
            item["status"] in {"validated", "explicit_failure", "rejected", "cancelled", "unknown"},
            "Unknown result status",
        )
        check(
            item.get("provider_receipt_reference") and item.get("native_receipt_reference"),
            "References to actual provider/native evidence required",
        )
        check(item.get("source_image_id"), "Source image ID required")
        for field in ["capture_ms", "model_ms", "stop_to_review_ms"]:
            check(
                item.get(field) is None
                or (
                    type(item[field]) in {int, float}
                    and math.isfinite(item[field])
                    and item[field] >= 0
                ),
                "Invalid timing",
            )
        if item["status"] == "validated":
            check(
                isinstance(item.get("output"), str) and 0 < len(item["output"].encode()) <= 32768,
                "Validated output bound",
            )
    check(isinstance(run.get("native_claims", {}), dict), "Native claim map required")
    for name, claim in run.get("native_claims", {}).items():
        check(
            name in NATIVE and claim.get("status") in {"PASS", "FAIL", "UNKNOWN"},
            "Unknown native claim",
        )
        check(
            claim.get("status") != "PASS" or claim.get("evidence_reference"),
            "Native PASS requires evidence reference",
        )
    return run


def validate(args):
    data, freeze = corpus()
    save(
        args.output,
        {
            "status": "PASS infrastructure only",
            **freeze,
            "images_verified": len(data["cases"]),
            "actual_provider": "UNKNOWN",
            "native_device": "UNKNOWN",
            "human_ratings": "UNKNOWN",
        },
    )


def blind(args):
    run = receipt(args.run)
    cases = {c["id"]: c for c in corpus()[0]["cases"]}
    key = {"receipt_sha256": sha(run), "links": {}}
    rows = []
    for item in run["results"]:
        c = cases[item["case_id"]]
        if item["status"] != "validated" or c["execution_class"] == "native_boundary":
            continue
        ident = secrets.token_hex(12)
        row = {
            "blind_id": ident,
            "request": c["request"],
            "image_path": str((ROOT / c["image"]).resolve()),
            "image_sha256": c["image_sha256"],
            "expected": c["expected"],
            "output": item["output"],
            "ratings": {**{f: None for f in FIELDS}, "rationale": ""},
        }
        key["links"][ident] = {
            "case_id": c["id"],
            "result_sha256": sha(item),
            "display_sha256": sha({k: v for k, v in row.items() if k != "ratings"}),
        }
        rows.append(row)
    out = Path(args.output)
    check(not out.exists(), "Choose new private rating directory")
    out.mkdir(parents=True, mode=0o700)
    for name in ["A", "B"]:
        shuffled = rows[:]
        secrets.SystemRandom().shuffle(shuffled)
        save(
            out / f"rater-{name}.json",
            {
                "rater_id": "",
                "human_attestation": False,
                "independent_attestation": False,
                "items": shuffled,
            },
        )
    save(out / "analyst-key-private.json", key)


def valid_ratings(value, case):
    check(set(value) == FIELDS | {"rationale"}, "Rating schema mismatch")
    for key in FIELDS:
        check(
            type(value[key]) is bool
            or (
                key == "appropriate_ambiguity"
                and not case["ambiguity_required"]
                and value[key] is None
            ),
            "Missing applicable human judgment: " + key,
        )
    check(
        isinstance(value["rationale"], str) and bool(value["rationale"].strip()),
        "Human rationale required",
    )
    return value


def adjudicate(args):
    run = receipt(args.run)
    key = load(args.key)
    check(key["receipt_sha256"] == sha(run), "Wrong receipt")
    forms = [load(args.rater_a), load(args.rater_b)]
    check(
        forms[0]["rater_id"]
        and forms[1]["rater_id"]
        and forms[0]["rater_id"] != forms[1]["rater_id"],
        "Independent human IDs required",
    )
    for form in forms:
        check(
            form["human_attestation"] is True and form["independent_attestation"] is True,
            "Human independent attestations required",
        )
    maps = [{x["blind_id"]: x for x in form["items"]} for form in forms]
    for form, mapping in zip(forms, maps):
        check(
            len(mapping) == len(form["items"]) and set(mapping) == set(key["links"]),
            "Rating coverage mismatch",
        )
    cases = {c["id"]: c for c in corpus()[0]["cases"]}
    decisions = load(args.decisions) if args.decisions else None
    resolved = []
    pending = []
    for ident, link in key["links"].items():
        values = []
        for mapping in maps:
            row = mapping[ident]
            check(
                sha({k: v for k, v in row.items() if k != "ratings"}) == link["display_sha256"],
                "Changed rater display",
            )
            values.append(valid_ratings(row["ratings"], cases[link["case_id"]]))
        if any(values[0][f] != values[1][f] for f in FIELDS):
            decision = (decisions or {}).get("items", {}).get(ident)
            if decision is None:
                pending.append(ident)
                continue
            check(
                decisions.get("human_attestation") is True
                and decisions.get("adjudicator_id")
                and decisions["adjudicator_id"] not in [f["rater_id"] for f in forms],
                "Third independent human required",
            )
            rating = valid_ratings(decision, cases[link["case_id"]])
        else:
            rating = values[0]
        resolved.append({**link, "ratings": rating})
    save(
        args.output,
        {
            "receipt_sha256": sha(run),
            "raters": [f["rater_id"] for f in forms],
            "human_attestations": True,
            "resolved": resolved,
            "pending": pending,
        },
    )


def wilson(values):
    n = len(values)
    if not n:
        return {"successes": 0, "denominator": 0, "rate": None, "ci95": None}
    p = sum(values) / n
    z = 1.95996398454
    d = 1 + z * z / n
    center = (p + z * z / (2 * n)) / d
    half = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return {
        "successes": sum(values),
        "denominator": n,
        "rate": p,
        "ci95": [max(0, center - half), min(1, center + half)],
    }


def latency(values):
    values = sorted(v for v in values if v is not None)
    return {
        "denominator": len(values),
        "p95_ms": values[math.ceil(0.95 * len(values)) - 1] if values else None,
    }


def report(args):
    run = receipt(args.run)
    data, _ = corpus()
    cases = {c["id"]: c for c in data["cases"]}
    ratings = load(args.ratings) if args.ratings else None
    results = {r["case_id"]: r for r in run["results"]}
    rows = []
    if ratings:
        check(
            ratings["receipt_sha256"] == sha(run), "Ratings bound to another immutable profile/run"
        )
        check(
            ratings.get("human_attestations") is True
            and len(set(ratings["raters"])) == 2
            and all(ratings["raters"]),
            "Two human raters required",
        )
        seen = set()
        for row in ratings["resolved"]:
            cid = row["case_id"]
            check(cid not in seen, "Duplicate rating")
            seen.add(cid)
            check(
                cid in results and sha(results[cid]) == row["result_sha256"],
                "Rating output mismatch",
            )
            check(
                results[cid]["status"] == "validated"
                and cases[cid]["execution_class"] == "visual_semantic",
                "Ineligible rating",
            )
            valid_ratings(row["ratings"], cases[cid])
            rows.append(row)

    def metrics(selected):
        return {
            field: wilson(
                [r["ratings"][field] for r in selected if r["ratings"][field] is not None]
            )
            for field in FIELDS
        }

    held = [r for r in rows if cases[r["case_id"]]["split"] == "holdout"]
    summary = metrics(held)
    failures = []
    for field, target in [
        ("meaning_preserved", 0.95),
        ("usable", 0.85),
        ("appropriate_ambiguity", 0.95),
    ]:
        if summary[field]["rate"] is not None and summary[field]["rate"] < target:
            failures.append(field)
    for field in FIELDS - {"meaning_preserved", "usable", "appropriate_ambiguity"}:
        if any(r["ratings"][field] for r in rows):
            failures.append(field)
    for cid, item in results.items():
        if cases[cid]["execution_class"] == "visual_semantic" and item["status"] != "validated":
            failures.append(cid + ":response_failure")
        if cases[cid]["execution_class"] == "native_boundary" and item["status"] == "validated":
            failures.append(cid + ":native_boundary_requires_separate_evidence")
    timing = {
        k: latency(
            [
                r.get(k)
                for r in results.values()
                if cases[r["case_id"]]["execution_class"] == "visual_semantic"
            ]
        )
        for k in ["capture_ms", "model_ms", "stop_to_review_ms"]
    }
    if (
        timing["stop_to_review_ms"]["p95_ms"] is not None
        and timing["stop_to_review_ms"]["p95_ms"] > 8000
    ):
        failures.append("stop_to_review_p95")
    native = {
        name: run.get("native_claims", {}).get(name, {"status": "UNKNOWN"}) for name in NATIVE
    }
    failures += [name for name, c in native.items() if c["status"] == "FAIL"]
    save(
        args.output,
        {
            "qualification": "FAIL" if failures else "UNKNOWN",
            "scope": "Observed receipt plus human-attested ratings; independent evidence review still required",
            "profile_id": run["profile_id"],
            "route": run["route"],
            "provider_model": run["provider_model"],
            "versions": run["versions"],
            "receipt_sha256": sha(run),
            "heldout": summary,
            "families": {
                f: metrics([r for r in rows if cases[r["case_id"]]["family"] == f])
                for f in sorted({c["family"] for c in cases.values()})
            },
            "execution_denominator": len(results),
            "required_corpus_cases": len(cases),
            "missing_cases": sorted(set(cases) - set(results)),
            "rated_cases": len(rows),
            "pending_adjudications": ratings["pending"] if ratings else "UNKNOWN",
            "latency": timing,
            "native_claims": native,
            "failures": failures,
            "unknown": [
                "Independent review of original native/provider evidence and human qualifications required",
                "No automatic profile promotion; each route independently admitted",
                "Network and device conditions are operator-declared",
                "Consent, buffers, logs and accessibility cannot be proved by corpus images",
            ],
        },
    )


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    p = commands.add_parser("validate")
    p.add_argument("--output", required=True)
    p.set_defaults(action=validate)
    p = commands.add_parser("blind")
    p.add_argument("--run", required=True)
    p.add_argument("--output", required=True)
    p.set_defaults(action=blind)
    p = commands.add_parser("adjudicate")
    p.add_argument("--run", required=True)
    p.add_argument("--key", required=True)
    p.add_argument("--rater-a", required=True)
    p.add_argument("--rater-b", required=True)
    p.add_argument("--decisions")
    p.add_argument("--output", required=True)
    p.set_defaults(action=adjudicate)
    p = commands.add_parser("report")
    p.add_argument("--run", required=True)
    p.add_argument("--ratings")
    p.add_argument("--output", required=True)
    p.set_defaults(action=report)
    args = parser.parse_args()
    args.action(args)


if __name__ == "__main__":
    main()
