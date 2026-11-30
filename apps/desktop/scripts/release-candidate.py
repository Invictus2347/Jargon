#!/usr/bin/env python3
"""Bind a non-public installer candidate to exact source and artifact bytes."""

import argparse
import hashlib
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parents[3]


def tag_commit(tag):
    if not re.fullmatch(r"jargon-v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Candidate requires a version tag")
    try:
        return subprocess.check_output(
            ["git", "-C", str(ROOT), "rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}"],
            stderr=subprocess.DEVNULL,
            text=True,
        ).strip()
    except subprocess.CalledProcessError as error:
        raise ValueError("Candidate tag does not exist") from error


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def candidate(tag, commit, mode, artifacts):
    if not re.fullmatch(r"jargon-v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Candidate requires a version tag")
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Candidate requires a full source commit")
    if mode not in {"signed", "development"}:
        raise ValueError("Unknown signing mode")
    if len({path.name for path in artifacts}) != len(artifacts):
        raise ValueError("Artifact names must be unique")
    return {
        "tag": tag,
        "source_commit": commit,
        "signing_mode": mode,
        "publication": "NOT_AUTHORIZED",
        "native_install_and_upgrade": "UNKNOWN",
        "model_provider_qualification": "UNKNOWN",
        "artifacts": [
            {"name": path.name, "bytes": path.stat().st_size, "sha256": sha256(path)}
            for path in sorted(artifacts)
        ],
    }


def verify(manifest, artifacts):
    expected = manifest["artifacts"]
    if len(expected) != len(artifacts) or len({path.name for path in artifacts}) != len(artifacts):
        raise ValueError("Artifact set mismatch")
    actual = {path.name: path for path in artifacts}
    for item in expected:
        path = actual.get(item["name"])
        if path is None or path.stat().st_size != item["bytes"] or sha256(path) != item["sha256"]:
            raise ValueError("Artifact hash mismatch")
    if len({item["name"] for item in expected}) != len(expected):
        raise ValueError("Duplicate artifact in manifest")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--tag", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--mode", choices=("signed", "development"), required=True)
    parser.add_argument("--output", type=pathlib.Path, required=True)
    parser.add_argument("artifacts", type=pathlib.Path, nargs="+")
    args = parser.parse_args()
    try:
        manifest = candidate(args.tag, args.commit, args.mode, args.artifacts)
        if tag_commit(args.tag) != args.commit:
            parser.error("Tag does not match source commit")
        verify(manifest, args.artifacts)
    except ValueError as error:
        parser.error(str(error))
    with args.output.open("x") as destination:
        json.dump(manifest, destination, indent=2, sort_keys=True)
        destination.write("\n")
