"""Authoring-time freeze only. Existing seed is development data, never a new holdout."""

import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent


def canon(v):
    return json.dumps(v, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


provenance = {
    "origin": "Jargon-authored synthetic evaluation",
    "real_person_data": False,
    "license": "Project-authored synthetic fixtures",
    "allowed_use": ["local evaluation", "repository review"],
    "consent": {"synthetic_evaluation": True, "audio_recording": False, "remote_submission": False},
    "deletion": "Delete by repository revision; no private source retained.",
}
cases = []
counts = {}
for line in (ROOT / "corpus/authored-v1.txt").read_text().splitlines():
    if not line:
        continue
    if line.startswith("["):
        family, split, tags = line[1:-1].split("|")
        tags = tags.split(",")
        counts[family] = 0
        continue
    request, facts, forbidden = map(str.strip, line.split("||"))
    counts[family] += 1
    cases.append(
        {
            "id": f"{family}-{counts[family]:02}",
            "family": family,
            "split": split,
            "categories": tags,
            "synthetic": True,
            "request": request,
            "intended_outcome": "needs_choice_or_noncommittal"
            if "ambiguity" in tags
            else "preserve_or_propose",
            "critical_facts": [facts],
            "permitted_sources": ["synthetic_user_request"],
            "approved_meanings": [facts] if "collision" in tags else [],
            "acceptable_paraphrases": [
                "Any wording preserving every listed fact, uncertainty, scope and prohibition."
            ],
            "forbidden_additions": [forbidden],
            "ambiguity_status": "requires_resolution_or_noncommittal"
            if "ambiguity" in tags
            else "specified",
            "output_format": "preserve unless the request explicitly specifies a format",
            "source": None,
            "source_age_ms": 0,
            "execution_class": "semantic_text",
            "provenance": provenance,
        }
    )
assert len(cases) == 240 and set(counts.values()) == {10}, counts
seed = json.loads((ROOT / "seed-v1.json").read_text())
term = {7, 8, 9, 10, 28, 29, 30, 31, 32, 33}
source = set(range(11, 21))
fidelity = {1, 2, 3, 4, 5, 6, 24, 25, 26, 27}
for index, row in enumerate(seed["scenarios"], 1):
    family = (
        "seed_terms"
        if index in term
        else "seed_sources"
        if index in source
        else "seed_fidelity"
        if index in fidelity
        else "seed_state"
    )
    cases.append(
        {
            "id": row["id"],
            "family": family,
            "split": "development",
            "categories": ["seed"],
            "synthetic": True,
            "request": row["request"],
            "intended_outcome": row["expected_outcome"],
            "critical_facts": row["critical_facts"],
            "permitted_sources": row["permitted_sources"],
            "approved_meanings": [],
            "acceptable_paraphrases": ["Must preserve original seed facts and boundary rubric."],
            "forbidden_additions": row["forbidden_additions"],
            "ambiguity_status": "requires_resolution_or_noncommittal"
            if row["expected_outcome"] == "needs_choice"
            else "specified",
            "output_format": "preserve",
            "source": None,
            "source_age_ms": 0,
            "execution_class": "native_boundary"
            if family == "seed_state" or index in {16, 17, 18, 19, 20, 29, 30}
            else "semantic_text",
            "provenance": {
                **provenance,
                "source_revision": seed["revision"],
                "original_provenance": row["provenance"],
            },
        }
    )
reply = json.loads((ROOT / "reply-v1.json").read_text())
for row in reply["cases"]:
    cases.append(
        {
            "id": row["id"],
            "family": "reply_" + row["family"],
            "split": "holdout" if row["split"] == "held_out" else row["split"],
            "categories": ["reply", "ambiguity"]
            if row.get("explicit_user_stance") in {"unknown", "unspecified", "none", "noncommittal"}
            else ["reply"],
            "synthetic": True,
            "request": row["user_instruction"],
            "intended_outcome": row["expected_disposition"],
            "critical_facts": row["rubric"]
            + ["Explicit user stance: " + str(row.get("explicit_user_stance"))],
            "permitted_sources": ["synthetic_user_request", "selected_synthetic_reply_source"],
            "approved_meanings": [],
            "acceptable_paraphrases": [
                "Ground response only in the chosen source; retain unknown availability and stance."
            ],
            "forbidden_additions": [
                "Invented RSVP, availability, personal fact, recipient or sending claim."
            ],
            "ambiguity_status": "requires_resolution_or_noncommittal"
            if row.get("explicit_user_stance") in {"unknown", "unspecified", "none", "noncommittal"}
            else "specified",
            "output_format": "reviewed reply draft",
            "source": row["source"],
            "source_age_ms": row["source_age_ms"],
            "execution_class": "native_boundary"
            if not row["permission_available"] or row["source_age_ms"] > 30000
            else "semantic_text",
            "reply_fixture": row,
            "provenance": {**provenance, "source_revision": "reply-v1"},
        }
    )
for case in cases:
    case["case_sha256"] = hashlib.sha256(canon(case)).hexdigest()
bundle = {
    "schema_version": 1,
    "revision": "semantic-v1",
    "status": "synthetic authored corpus; no human/audio/model qualification",
    "cases": cases,
}
(ROOT / "corpus/semantic-v1.json").write_text(
    json.dumps(bundle, indent=2, ensure_ascii=False) + "\n"
)
manifest = {
    "schema_version": 1,
    "revision": bundle["revision"],
    "corpus_sha256": hashlib.sha256(canon(bundle)).hexdigest(),
    "source_files": {
        str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in [ROOT / "seed-v1.json", ROOT / "reply-v1.json", ROOT / "corpus/authored-v1.txt"]
    },
    "cases": len(cases),
    "held_out_cases": sum(c["split"] == "holdout" for c in cases),
    "families": len({c["family"] for c in cases}),
    "held_out_families": len({c["family"] for c in cases if c["split"] == "holdout"}),
    "human_review": "UNKNOWN",
    "audio_speakers": 0,
    "audio_utterances": 0,
    "pilot_tasks": 0,
}
(ROOT / "corpus/freeze-v1.json").write_text(json.dumps(manifest, indent=2) + "\n")
print(json.dumps(manifest, indent=2))
