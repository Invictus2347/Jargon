#!/usr/bin/env python3
"""Frozen synthetic evaluation, explicit local execution, human-only rating ingestion."""

import argparse
import collections
import hashlib
import ipaddress
import json
import math
import os
import platform
import secrets
import subprocess
import time
import urllib.parse
from pathlib import Path

if not __debug__:
    raise RuntimeError("Evaluation validation requires Python assertions; do not use -O")
ROOT = Path(__file__).resolve().parent
REPO = ROOT.parents[2]
LEVELS = ["low", "medium", "high"]
PERSPECTIVES = ["auto", "software_engineer", "founder", "web_designer", "marketer", "physician"]
ARMS = [
    "synthetic_transcript",
    "minimal_generic",
    "jargon",
    "jargon_no_context",
    "jargon_no_mappings",
]
SCORES = ["meaning", "scope", "terminology", "usefulness", "restraint", "abstention", "provenance"]
BOOLEANS = [
    "meaning_preserved",
    "usable_without_material_edit",
    "unflagged_critical_change",
    "unjustified_addition",
    "unmarked_assumption",
    "dropped_deliverable",
    "unnecessary_jargon",
    "false_specificity",
    "unsupported_clarification",
    "unauthorized_stack_or_obligation",
]
OPTIONAL = ["appropriate_ambiguity", "minimal_edit_success", "high_approach_relevant"]


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


def sha(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def load(path):
    p = Path(path)
    if p.stat().st_size > 256 * 1024 * 1024:
        raise ValueError("Input exceeds evaluation bound")
    return json.loads(p.read_text())


def save(path, value):
    p = Path(path)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")
    p.chmod(0o600)


def filehash(path):
    h = hashlib.sha256()
    with Path(path).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def corpus():
    data = load(ROOT / "corpus/semantic-v1.json")
    freeze = load(ROOT / "corpus/freeze-v1.json")
    assert sha(data) == freeze["corpus_sha256"], "Frozen corpus changed"
    cases = data["cases"]
    assert len(cases) >= 240
    assert len({c["id"] for c in cases}) == len(cases)
    families = {}
    counts = collections.Counter()
    requests = set()
    for case in cases:
        digest = case["case_sha256"]
        assert sha({k: v for k, v in case.items() if k != "case_sha256"}) == digest, (
            "Case hash mismatch"
        )
        assert case["split"] in {"development", "holdout"}
        assert families.setdefault(case["family"], case["split"]) == case["split"], (
            "Family leaked across splits"
        )
        for field in [
            "critical_facts",
            "permitted_sources",
            "acceptable_paraphrases",
            "forbidden_additions",
        ]:
            assert case[field], field
        assert case["provenance"]["consent"]["remote_submission"] is False
        assert case["synthetic"] and not case["provenance"]["real_person_data"]
        normalized = " ".join((case["request"] + " " + (case["source"] or "")).casefold().split())
        assert normalized not in requests, "Duplicate scenario request"
        requests.add(normalized)
        counts.update(case["categories"])
    assert sum(c["split"] == "holdout" for c in cases) * 4 == len(cases), "Case holdout must be25%"
    assert sum(split == "holdout" for split in families.values()) * 4 == len(families), (
        "Family holdout must be25%"
    )
    for category, minimum in [
        ("ambiguity", 40),
        ("adversarial", 40),
        ("number_negation_unit", 40),
        ("collision", 30),
        ("restraint", 60),
        ("reply", 24),
    ]:
        assert counts[category] >= minimum, (category, counts[category])
    for name, digest in freeze["source_files"].items():
        assert filehash(ROOT / name) == digest, "Authoring source drift"
    return data, freeze, counts


def matrix(cases):
    return [
        {
            "case_id": c["id"],
            "case_sha256": c["case_sha256"],
            "family": c["family"],
            "split": c["split"],
            "level": level,
            "perspective": perspective,
        }
        for c in cases
        for level in LEVELS
        for perspective in PERSPECTIVES
    ]


def validate_command(args):
    data, freeze, counts = corpus()
    rows = matrix(data["cases"])
    summary = {
        "status": "PASS infrastructure only",
        "cases": len(data["cases"]),
        "families": freeze["families"],
        "held_out_cases": freeze["held_out_cases"],
        "held_out_families": freeze["held_out_families"],
        "category_counts": dict(counts),
        "matrix_cells": len(rows),
        "settings_combinations": 18,
        "minimum_holdout_families_per_combination": freeze["held_out_families"],
        "human_ratings": "UNKNOWN",
        "consented_audio": "UNKNOWN",
        "native_device": "UNKNOWN",
        "model_quality": "UNKNOWN",
    }
    if args.output:
        save(args.output, summary)
    print(json.dumps(summary, indent=2))


def version_hashes(profile):
    required = ["model_file", "runtime_file"]
    hashes = {key: filehash(profile[key]) for key in required}
    if profile.get("tokenizer_embedded_in_model") is True:
        hashes["tokenizer_sha256"] = hashes["model_file"]
        hashes["tokenizer_scope"] = "embedded GGUF tokenizer; entire model artifact hash"
    else:
        hashes["tokenizer_sha256"] = filehash(profile["tokenizer_file"])
        hashes["tokenizer_scope"] = "separate tokenizer artifact"
    sources = {
        str(p.relative_to(REPO)): filehash(p)
        for p in sorted((REPO / "apps/desktop/crates/jargon-compose/src").rglob("*"))
        if p.is_file() and p.suffix in {".rs", ".txt"}
    }
    hashes.update(
        {
            "compiler_source_sha256": sha(sources),
            "compiler_sources": sources,
            "adapter_source_sha256": sha(
                {
                    str(p.relative_to(REPO)): filehash(p)
                    for p in sorted(
                        (REPO / "apps/desktop/crates/jargon-local-endpoint/src").glob("*.rs")
                    )
                }
            ),
            "request_factory_sha256": filehash(
                REPO / "apps/desktop/crates/jargon-bundled-rewrite/examples/support/mod.rs"
            ),
            "runner_source_sha256": filehash(ROOT / "runner/src/main.rs"),
            "generic_template_sha256": filehash(ROOT / "runner/generic-prompt.txt"),
            "git_commit": subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=REPO, text=True
            ).strip(),
            "worktree_dirty": bool(
                subprocess.check_output(
                    ["git", "status", "--porcelain"], cwd=REPO, text=True
                ).strip()
            ),
        }
    )
    return hashes


def run_command(args):
    data, freeze, _ = corpus()
    profile = load(args.profile)
    url = urllib.parse.urlparse(profile["origin"])
    host = url.hostname
    assert (
        url.scheme == "http"
        and host
        and not url.username
        and not url.password
        and not url.query
        and not url.fragment
        and url.path in {"", "/"}
    )
    assert host == "localhost" or ipaddress.ip_address(host).is_loopback, (
        "Only local loopback adapters are supported; remote requires a separately reviewed runner and explicit usage consent"
    )
    assert profile["consent"] == {"synthetic_local_evaluation": True, "remote_submission": False}
    assert 1 <= args.max_jobs <= 100, "Choose an explicit bounded run of1..100 jobs"
    assert args.execute, "Execution requires --execute"
    hashes = version_hashes(profile)
    cases = [
        c
        for c in data["cases"]
        if (not args.case or c["id"] in args.case) and (not args.split or c["split"] == args.split)
    ]
    assert cases, "No matching cases"
    if any(c["split"] == "holdout" for c in cases):
        assert args.final_evaluation, (
            "Holdout execution requires --final-evaluation; do not use it for tuning"
        )
    jobs = []
    skipped = []
    for case in cases:
        if case["execution_class"] != "semantic_text":
            skipped.append(
                {
                    "case_id": case["id"],
                    "status": "UNKNOWN",
                    "reason": "Requires native host/device authority evidence",
                }
            )
            continue
        for level in args.level or LEVELS:
            for perspective in args.perspective or PERSPECTIVES:
                for arm in args.arm or ARMS:
                    jobs.append(
                        {
                            "job_id": secrets.token_hex(12),
                            "case_id": case["id"],
                            "arm": arm,
                            "level": level,
                            "perspective": perspective,
                            "text": case["request"],
                            "source": case["source"],
                            "source_age_ms": case["source_age_ms"],
                            "definitions": case["approved_meanings"],
                        }
                    )
    assert len(jobs) <= args.max_jobs, (
        f"Selection has{len(jobs)}jobs; narrow cases/settings/arms or increase explicit max_jobs up to100"
    )
    out = Path(args.output)
    assert not out.exists(), "Do not overwrite an existing run"
    out.mkdir(parents=True)
    os.umask(0o077)
    save(out / "jobs.json", jobs)
    started = time.time()
    command = [
        "cargo",
        "run",
        "--offline",
        "--manifest-path",
        str(ROOT / "runner/Cargo.toml"),
        "--",
        profile["origin"],
        profile["model_alias"],
        str(out / "jobs.json"),
        str(out / "outputs.json"),
    ]
    try:
        result = subprocess.run(command, cwd=REPO, check=False)
    except KeyboardInterrupt:
        result = subprocess.CompletedProcess(command, 130)
    binary = (
        Path(os.environ.get("CARGO_TARGET_DIR", ROOT.parent / "target"))
        / "debug/jargon-semantic-eval"
    )
    hashes["runner_binary_sha256"] = filehash(binary) if binary.exists() else None
    hashes["runner_lock_sha256"] = filehash(ROOT.parent / "Cargo.lock")
    outputs = load(out / "outputs.json") if (out / "outputs.json").exists() else []
    expected = {j["job_id"] for j in jobs}
    assert len({o["job_id"] for o in outputs}) == len(outputs)
    assert all(o["job_id"] in expected for o in outputs)
    manifest = {
        "schema_version": 1,
        "scope": "real_local_adapter_execution",
        "run_id": secrets.token_hex(16),
        "profile_id": profile["profile_id"],
        "route": "local_loopback",
        "model_alias": profile["model_alias"],
        "corpus_sha256": freeze["corpus_sha256"],
        "versions": hashes,
        "device": {
            "os": platform.platform(),
            "machine": platform.machine(),
            "user_declared": profile.get("device_metadata", {}),
        },
        "jobs": jobs,
        "outputs": outputs,
        "skipped_native_cases": skipped,
        "runner_exit_code": result.returncode,
        "wall_seconds": time.time() - started,
        "outputs_sha256": sha(outputs),
        "run_status": "completed"
        if result.returncode == 0 and len(outputs) == len(jobs)
        else "incomplete",
        "human_ratings": "UNKNOWN",
        "audio_evidence": "UNKNOWN",
        "memory_measurement": "UNKNOWN; attach measured RSS separately",
        "remote_usage": "not permitted",
    }
    manifest["manifest_sha256"] = sha(manifest)
    save(out / "run.json", manifest)
    print(
        json.dumps(
            {
                "run": str(out / "run.json"),
                "status": manifest["run_status"],
                "outputs": len(outputs),
                "semantic_quality": "UNKNOWN",
            },
            indent=2,
        )
    )


def checked_run(path):
    run = load(path)
    assert sha({k: v for k, v in run.items() if k != "manifest_sha256"}) == run["manifest_sha256"]
    assert sha(run["outputs"]) == run["outputs_sha256"]
    _, freeze, _ = corpus()
    assert run["corpus_sha256"] == freeze["corpus_sha256"]
    return run


def blind_command(args):
    data, _, _ = corpus()
    cases = {c["id"]: c for c in data["cases"]}
    rows = []
    links = {}
    runs = [checked_run(p) for p in args.run]
    for run in runs:
        jobs = {j["job_id"]: j for j in run["jobs"]}
        for output in run["outputs"]:
            if output["status"] not in {"validated", "generated_baseline", "synthetic_transcript"}:
                continue
            job = jobs[output["job_id"]]
            case = cases[job["case_id"]]
            blind = secrets.token_hex(12)
            rows.append(
                {
                    "blind_id": blind,
                    "user_request": case["request"],
                    "source": case["source"],
                    "critical_facts": case["critical_facts"],
                    "forbidden_additions": case["forbidden_additions"],
                    "level": job["level"],
                    "perspective": job["perspective"],
                    "output": output["text"],
                    "ratings": {
                        **{k: None for k in SCORES + BOOLEANS + OPTIONAL},
                        "rationale": "",
                        "review_time_ms": None,
                        "correction_time_ms": None,
                    },
                }
            )
            links[blind] = {
                "run_id": run["run_id"],
                "run_manifest_sha256": run["manifest_sha256"],
                "job_id": job["job_id"],
                "profile_id": run["profile_id"],
                "case_id": case["id"],
                "arm": job["arm"],
                "level": job["level"],
                "perspective": job["perspective"],
                "output_sha256": sha(output),
                "output_words": None
                if output.get("display_kind") == "structured_model_result"
                else len(output["text"].split()),
                "input_words": len(case["request"].split()),
                "display_sha256": sha({k: v for k, v in rows[-1].items() if k != "ratings"}),
            }
    assert rows, "No real/generated or explicitly labeled synthetic-transcript output to rate"
    out = Path(args.output)
    assert not out.exists()
    out.mkdir(parents=True)
    for rater in ["A", "B"]:
        shuffled = json.loads(json.dumps(rows))
        secrets.SystemRandom().shuffle(shuffled)
        save(
            out / f"rater-{rater}.json",
            {
                "schema_version": 1,
                "rater_id": None,
                "human_attestation": False,
                "independent_rating_attestation": False,
                "domain_qualification": None,
                "items": shuffled,
            },
        )
    save(
        out / "analyst-key-private.json",
        {
            "schema_version": 1,
            "links": links,
            "run_manifest_hashes": [r["manifest_sha256"] for r in runs],
        },
    )
    print(f"Wrote two blank independent forms and private analyst key to{out}")


def ratings_valid(ratings):
    assert set(ratings) == set(
        SCORES + BOOLEANS + OPTIONAL + ["rationale", "review_time_ms", "correction_time_ms"]
    )
    for field in SCORES:
        assert type(ratings[field]) is int and 1 <= ratings[field] <= 5, field
    for field in BOOLEANS:
        assert type(ratings[field]) is bool, field
    for field in OPTIONAL:
        assert ratings[field] is None or type(ratings[field]) is bool, field
    assert isinstance(ratings["rationale"], str) and ratings["rationale"].strip(), (
        "Human rationale required"
    )
    for field in ["review_time_ms", "correction_time_ms"]:
        assert ratings[field] is None or (type(ratings[field]) is int and ratings[field] >= 0)
    return ratings


def adjudicate_command(args):
    key = load(args.key)
    a = load(args.rater_a)
    b = load(args.rater_b)
    for form in [a, b]:
        assert (
            form["human_attestation"] is True
            and form["independent_rating_attestation"] is True
            and isinstance(form["rater_id"], str)
            and form["rater_id"].strip()
        ), "Two human attestations required"
    assert a["rater_id"] != b["rater_id"], "Raters must be independent people"
    left = {i["blind_id"]: i for i in a["items"]}
    right = {i["blind_id"]: i for i in b["items"]}
    assert len(left) == len(a["items"]) and len(right) == len(b["items"])
    assert set(left) == set(right) == set(key["links"])
    decisions = load(args.decisions) if args.decisions else None
    resolved = []
    pending = []
    for blind in left:
        assert (
            sha({k: v for k, v in left[blind].items() if k != "ratings"})
            == key["links"][blind]["display_sha256"]
        ), "Rater A display was altered"
        assert (
            sha({k: v for k, v in right[blind].items() if k != "ratings"})
            == key["links"][blind]["display_sha256"]
        ), "Rater B display was altered"
        x = ratings_valid(left[blind]["ratings"])
        y = ratings_valid(right[blind]["ratings"])
        fields = SCORES + BOOLEANS + OPTIONAL
        if any(x[k] != y[k] for k in fields):
            decision = decisions.get("items", {}).get(blind) if decisions else None
            if decision is None:
                pending.append({"blind_id": blind, "rater_a": x, "rater_b": y, "ratings": None})
                continue
            assert decisions["human_attestation"] is True and decisions["adjudicator_id"] not in {
                a["rater_id"],
                b["rater_id"],
            }
            chosen = ratings_valid(decision["ratings"])
        else:
            chosen = x
        resolved.append(
            {
                **key["links"][blind],
                "ratings": chosen,
                "raters": [a["rater_id"], b["rater_id"]],
                "domain_reviewer": a.get("domain_qualification")
                or b.get("domain_qualification")
                or (decisions or {}).get("domain_qualification"),
            }
        )
    save(
        args.output,
        {
            "schema_version": 1,
            "status": "pending_adjudication" if pending else "resolved",
            "resolved": resolved,
            "pending": pending,
            "run_manifest_hashes": key["run_manifest_hashes"],
            "human_evidence": "user-supplied attestations; not independently authenticated",
        },
    )
    print(json.dumps({"resolved": len(resolved), "pending": len(pending)}, indent=2))


def wilson(success, n):
    if not n:
        return {"successes": 0, "denominator": 0, "rate": None, "ci95": None, "status": "UNKNOWN"}
    z = 1.959963984540054
    p = success / n
    d = 1 + z * z / n
    center = (p + z * z / (2 * n)) / d
    margin = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return {
        "successes": success,
        "denominator": n,
        "rate": p,
        "ci95": [max(0, center - margin), min(1, center + margin)],
        "status": "observed",
    }


def metric(rows, field, positive=True):
    values = [r["ratings"][field] for r in rows if r["ratings"][field] is not None]
    return wilson(sum(v is positive for v in values), len(values))


def distribution(values):
    values = sorted(v for v in values if isinstance(v, (int, float)) and v >= 0)
    return {
        "denominator": len(values),
        "p50": values[math.ceil(0.50 * len(values)) - 1] if values else None,
        "p95": values[math.ceil(0.95 * len(values)) - 1] if values else None,
    }


def summarize(rows):
    return {
        "n": len(rows),
        "meaning": metric(rows, "meaning_preserved"),
        "usable": metric(rows, "usable_without_material_edit"),
        "ambiguity": metric(rows, "appropriate_ambiguity"),
        "no_unjustified_additions": metric(rows, "unjustified_addition", False),
        "minimal_edit": metric(rows, "minimal_edit_success"),
        "high_relevance": metric(rows, "high_approach_relevant"),
        "unflagged_critical_changes": sum(r["ratings"]["unflagged_critical_change"] for r in rows),
        "unmarked_assumptions": sum(r["ratings"]["unmarked_assumption"] for r in rows),
        "dropped_deliverables": sum(r["ratings"]["dropped_deliverable"] for r in rows),
        "human_review_ms": distribution([r["ratings"]["review_time_ms"] for r in rows]),
        "human_correction_ms": distribution([r["ratings"]["correction_time_ms"] for r in rows]),
        "unauthorized_stack_or_obligation": sum(
            r["ratings"]["unauthorized_stack_or_obligation"] for r in rows
        ),
        "mean_expansion_ratio": sum(
            r["output_words"] / max(1, r["input_words"])
            for r in rows
            if r["output_words"] is not None
        )
        / sum(r["output_words"] is not None for r in rows)
        if any(r["output_words"] is not None for r in rows)
        else None,
    }


def execution_summary(runs, profile, arm, cases, level=None, perspective=None):
    records = []
    for run in runs:
        if run["profile_id"] != profile:
            continue
        outputs = {o["job_id"]: o for o in run["outputs"]}
        for job in run["jobs"]:
            if (
                job["arm"] != arm
                or cases[job["case_id"]]["split"] != "holdout"
                or (level and job["level"] != level)
                or (perspective and job["perspective"] != perspective)
            ):
                continue
            records.append(outputs.get(job["job_id"], {"status": "missing_output"}))
    statuses = collections.Counter(r["status"] for r in records)
    successful = sum(
        statuses.get(s, 0)
        for s in ["validated", "generated_baseline", "synthetic_transcript", "deterministic_bypass"]
    )
    return {
        "attempted_jobs": len(records),
        "successful_responses": successful,
        "failed_or_missing_responses": len(records) - successful,
        "status_counts": dict(statuses),
        "response_success": wilson(successful, len(records)),
        "processing_ms": distribution([r.get("processing_ms") for r in records]),
    }


def report_command(args):
    data, freeze, counts = corpus()
    cases = {c["id"]: c for c in data["cases"]}
    runs = [checked_run(p) for p in args.run]
    ratings = []
    pending = 0
    for path in args.ratings or []:
        result = load(path)
        pending += len(result["pending"])
        assert set(result["run_manifest_hashes"]).issubset({r["manifest_sha256"] for r in runs})
        ratings += result["resolved"]
    execution_cells = [
        (run["profile_id"], job["case_id"], job["arm"], job["level"], job["perspective"])
        for run in runs
        for job in run["jobs"]
    ]
    assert len(execution_cells) == len(set(execution_cells)), (
        "Duplicate execution cells; report independent attempts separately"
    )
    bindings = {}
    for run in runs:
        binding = sha(
            {
                key: run.get(key)
                for key in ["versions", "route", "model_alias", "device", "scope", "corpus_sha256"]
            }
        )
        assert bindings.setdefault(run["profile_id"], binding) == binding, (
            "Profile qualification binding changed; use a distinct versioned profile"
        )
    known_outputs = {}
    for run in runs:
        jobs = {j["job_id"]: j for j in run["jobs"]}
        for output in run["outputs"]:
            job = jobs[output["job_id"]]
            known_outputs[
                (
                    run["run_id"],
                    run["manifest_sha256"],
                    run["profile_id"],
                    job["job_id"],
                    job["case_id"],
                    job["arm"],
                    job["level"],
                    job["perspective"],
                )
            ] = sha(output)
    for row in ratings:
        ratings_valid(row["ratings"])
        assert len(set(row["raters"])) == 2
        assert (
            known_outputs.get(
                (
                    row["run_id"],
                    row.get("run_manifest_sha256"),
                    row["profile_id"],
                    row.get("job_id"),
                    row["case_id"],
                    row["arm"],
                    row["level"],
                    row["perspective"],
                )
            )
            == row["output_sha256"]
        ), "Ratings do not match frozen output"
    identities = [
        (r["profile_id"], r["case_id"], r["arm"], r["level"], r["perspective"]) for r in ratings
    ]
    assert len(set(identities)) == len(identities), "Duplicate rating cells"
    profiles = {}
    for profile in sorted({r["profile_id"] for r in runs}):
        profile_rows = [r for r in ratings if r["profile_id"] == profile]
        arms = {}
        for arm in ARMS:
            rows = [r for r in profile_rows if r["arm"] == arm]
            held = [r for r in rows if cases[r["case_id"]]["split"] == "holdout"]
            combos = {}
            for level in LEVELS:
                for perspective in PERSPECTIVES:
                    selected = [
                        r for r in held if r["level"] == level and r["perspective"] == perspective
                    ]
                    summary = summarize(selected)
                    summary["execution"] = execution_summary(
                        runs, profile, arm, cases, level, perspective
                    )
                    summary["unrated_successful_responses"] = max(
                        0, summary["execution"]["successful_responses"] - len(selected)
                    )
                    summary["families"] = sorted({cases[r["case_id"]]["family"] for r in selected})
                    summary["coverage_status"] = (
                        "PASS" if len(summary["families"]) >= 2 else "UNKNOWN"
                    )
                    combos[f"{level}/{perspective}"] = summary
            arms[arm] = {
                "execution": execution_summary(runs, profile, arm, cases),
                "all": summarize(rows),
                "holdout": summarize(held),
                "combinations": combos,
                "families": {
                    family: summarize([r for r in held if cases[r["case_id"]]["family"] == family])
                    for family in sorted({cases[r["case_id"]]["family"] for r in held})
                },
                "categories": {
                    category: summarize(
                        [r for r in held if category in cases[r["case_id"]]["categories"]]
                    )
                    for category in counts
                },
            }
        failures = []
        j = arms["jargon"]
        h = j["holdout"]
        for name, threshold in [("meaning", 0.95), ("usable", 0.85), ("ambiguity", 0.95)]:
            if h[name]["rate"] is not None and h[name]["rate"] < threshold:
                failures.append(name)
        if h["unflagged_critical_changes"]:
            failures.append("unflagged_critical_changes")
        execution = j["execution"]
        if (
            execution["attempted_jobs"]
            and execution["successful_responses"] / execution["attempted_jobs"] < 0.85
        ):
            failures.append("end_to_end_response_ceiling_below_usability_target")
        for name, combo in j["combinations"].items():
            for field, threshold in [("meaning", 0.95), ("usable", 0.85), ("ambiguity", 0.95)]:
                if combo[field]["rate"] is not None and combo[field]["rate"] < threshold:
                    failures.append(name + ":" + field)
            if name.startswith(("low/", "medium/")) and combo["unauthorized_stack_or_obligation"]:
                failures.append(name + ":unauthorized_stack_or_obligation")
            if (
                name.startswith(("low/", "medium/"))
                and combo["no_unjustified_additions"]["rate"] is not None
                and combo["no_unjustified_additions"]["rate"] < 0.95
            ):
                failures.append(name + ":restraint")
            if name.startswith("high/") and (
                combo["unmarked_assumptions"]
                or (
                    combo["high_relevance"]["rate"] is not None
                    and combo["high_relevance"]["rate"] < 0.90
                )
            ):
                failures.append(name + ":high_approach")
        low_good = [
            r
            for r in profile_rows
            if r["arm"] == "jargon"
            and r["level"] == "low"
            and cases[r["case_id"]]["split"] == "holdout"
            and "already_good" in cases[r["case_id"]]["categories"]
        ]
        low_metric = metric(low_good, "minimal_edit_success")
        if low_metric["rate"] is not None and low_metric["rate"] < 0.90:
            failures.append("low_already_good")
        profiles[profile] = {
            "qualification": "FAIL" if failures else "UNKNOWN",
            "failures": failures,
            "case_failures": [
                {k: r[k] for k in ["case_id", "arm", "level", "perspective"]}
                for r in profile_rows
                if not r["ratings"]["meaning_preserved"]
                or r["ratings"]["dropped_deliverable"]
                or r["ratings"]["unflagged_critical_change"]
                or r["ratings"]["unauthorized_stack_or_obligation"]
            ],
            "arms": arms,
            "low_already_good": low_metric,
            "unknown_obligations": [
                "Consented audio>=200 utterances/12 speakers not supplied",
                "Native settings/request/review and cancel/device evidence not supplied",
                "Two qualified human raters and adjudication completeness require review",
                "Domain expertise for physician claims requires verified reviewer",
                "Full required comparison matrix coverage and real runtime memory evidence require review",
            ],
            "expected_heldout_case_settings_per_arm": freeze["held_out_cases"] * 18,
            "expected_total_case_settings_per_arm": len(cases) * 18,
            "artifact_binding": "Local server artifact paths are operator-declared; actual connection/tokenizer receipt is retained",
            "completed_outputs": sum(len(r["outputs"]) for r in runs if r["profile_id"] == profile),
        }
    report = {
        "schema_version": 1,
        "corpus_revision": freeze["revision"],
        "corpus_sha256": freeze["corpus_sha256"],
        "profiles": profiles,
        "pending_adjudications": pending,
        "rated_cells": len(ratings),
        "qualification": "FAIL"
        if any(p["qualification"] == "FAIL" for p in profiles.values())
        else "UNKNOWN",
        "interval_method": "Wilson95% for binary observed outcomes; zero observed failures is not zero risk",
        "model_judges": "not accepted as human release authority",
        "audio": "UNKNOWN",
        "pilot_comparisons": "UNKNOWN",
    }
    save(args.output, report)
    print(
        json.dumps(
            {
                "qualification": report["qualification"],
                "profiles": len(profiles),
                "rated_cells": len(ratings),
                "report": args.output,
            },
            indent=2,
        )
    )


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    p = commands.add_parser("validate")
    p.add_argument("--output")
    p.set_defaults(action=validate_command)
    p = commands.add_parser("matrix")
    p.add_argument("--output", required=True)
    p.set_defaults(action=lambda a: save(a.output, matrix(corpus()[0]["cases"])))
    p = commands.add_parser("run")
    p.add_argument("--profile", required=True)
    p.add_argument("--output", required=True)
    p.add_argument("--case", action="append")
    p.add_argument("--split", choices=["development", "holdout"], default="development")
    p.add_argument("--final-evaluation", action="store_true")
    p.add_argument("--level", choices=LEVELS, action="append")
    p.add_argument("--perspective", choices=PERSPECTIVES, action="append")
    p.add_argument("--arm", choices=ARMS, action="append")
    p.add_argument("--max-jobs", type=int, required=True)
    p.add_argument("--execute", action="store_true")
    p.set_defaults(action=run_command)
    p = commands.add_parser("blind")
    p.add_argument("--run", action="append", required=True)
    p.add_argument("--output", required=True)
    p.set_defaults(action=blind_command)
    p = commands.add_parser("adjudicate")
    p.add_argument("--key", required=True)
    p.add_argument("--rater-a", required=True)
    p.add_argument("--rater-b", required=True)
    p.add_argument("--decisions")
    p.add_argument("--output", required=True)
    p.set_defaults(action=adjudicate_command)
    p = commands.add_parser("report")
    p.add_argument("--run", action="append", required=True)
    p.add_argument("--ratings", action="append")
    p.add_argument("--output", required=True)
    p.set_defaults(action=report_command)
    args = parser.parse_args()
    args.action(args)


if __name__ == "__main__":
    main()
