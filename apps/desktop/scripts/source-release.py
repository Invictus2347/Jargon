#!/usr/bin/env python3
"""Deterministic source archive from committed, allowlisted Git blobs."""

import argparse
import gzip
import hashlib
import io
import json
import pathlib
import re
import subprocess
import tarfile

ROOT = pathlib.Path(__file__).resolve().parents[3]
SUFFIXES = {
    ".rs",
    ".toml",
    ".lock",
    ".json",
    ".js",
    ".mjs",
    ".cjs",
    ".ts",
    ".tsx",
    ".css",
    ".html",
    ".md",
    ".txt",
    ".py",
    ".m",
    ".h",
    ".plist",
    ".svg",
    ".png",
    ".icns",
    ".yml",
    ".yaml",
    ".ax",
    ".http",
    ".sh",
    ".seed",
    ".in",
}
DENIED_PARTS = {
    "target",
    "node_modules",
    "dist",
    "runs",
    "__pycache__",
    ".git",
    ".env",
    "captures",
    "transcripts",
    "credentials",
    "models",
    "gen",
}
ROOT_FILES = {
    "README.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "CODE_OF_CONDUCT.md",
    "rust-toolchain.toml",
    ".gitignore",
    "LICENSE",
}
SECRETS = [
    re.compile(rb"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
    re.compile(rb"AKIA[0-9A-Z]{16}"),
    re.compile(rb"gh[pousr]_[A-Za-z0-9]{30,}"),
    re.compile(rb"sk-(?:proj-)?[A-Za-z0-9_-]{40,}"),
]


def allowed(name):
    p = pathlib.PurePosixPath(name)
    if p.is_absolute() or ".." in p.parts or any(part in DENIED_PARTS for part in p.parts):
        return False
    if name in ROOT_FILES or name in {
        ".github/workflows/ci.yml",
        ".github/workflows/release-candidate.yml",
    }:
        return True
    if name in {
        "brand/forest/app-icon.svg",
        "brand/forest/monogram.svg",
        "brand/forest/menu-bar-template.svg",
    }:
        return True
    if name.startswith("docs/"):
        return p.suffix == ".md"
    if not name.startswith("apps/desktop/"):
        return False
    if p.name in {".gitignore", ".prettierignore", "bun.lock"}:
        return True
    return p.suffix in SUFFIXES and not p.name.startswith(".")


def pinned_requirements(manifest):
    required = {}

    def visit(value):
        if isinstance(value, list):
            for item in value:
                visit(item)
        elif isinstance(value, dict):
            if "file" in value:
                relative = value["file"]
                digest = value.get("sha256", "")
                if not isinstance(relative, str):
                    raise ValueError("Invalid pinned notice path")
                part = pathlib.PurePosixPath(relative)
                if (
                    part.is_absolute()
                    or ".." in part.parts
                    or any(piece in DENIED_PARTS for piece in part.parts)
                ):
                    raise ValueError("Unsafe pinned notice path")
                if not re.fullmatch(r"[0-9a-f]{64}", digest):
                    raise ValueError("Invalid pinned notice hash")
                name = "apps/desktop/licenses/pinned/" + relative
                if name in required and required[name] != digest:
                    raise ValueError("Conflicting pinned notice hash")
                required[name] = digest
            for item in value.values():
                visit(item)

    visit(manifest)
    return required


def inspect_blob(name, mode, data):
    if mode not in {"100644", "100755"}:
        raise ValueError(f"Non-regular source entry: {name}")
    if len(data) > 16 * 1024 * 1024:
        raise ValueError(f"Oversized source entry: {name}")
    if any(pattern.search(data) for pattern in SECRETS):
        raise ValueError(f"Potential secret detected: {name}")
    if pathlib.PurePosixPath(name).suffix in {".png", ".icns"}:
        if not any(
            name.startswith(prefix)
            for prefix in (
                "apps/desktop/public/",
                "apps/desktop/src-tauri/icons/",
                "apps/desktop/eval/vision/images/",
            )
        ):
            raise ValueError(f"Unreviewed binary location: {name}")


def git(*args):
    return subprocess.check_output(["git", "-C", str(ROOT), *args])


def collect(ref):
    commit = git("rev-parse", "--verify", ref + "^{commit}").decode().strip()
    items = []
    rows = git("ls-tree", "-rz", commit).split(b"\0")
    manifest_name = "apps/desktop/licenses/pinned/manifest.json"
    has_manifest = any(row.endswith(b"\t" + manifest_name.encode()) for row in rows)
    pinned = (
        pinned_requirements(json.loads(git("show", commit + ":" + manifest_name)))
        if has_manifest
        else {}
    )
    for row in rows:
        if not row:
            continue
        info, raw = row.split(b"\t", 1)
        mode, kind, oid = info.decode().split()
        name = raw.decode("utf8")
        if not allowed(name) and name not in pinned:
            continue
        data = git("cat-file", "blob", oid)
        inspect_blob(name, mode, data)
        if name in pinned and hashlib.sha256(data).hexdigest() != pinned[name]:
            raise ValueError("Pinned notice hash mismatch: " + name)
        items.append((name, mode, data))
    required = {
        "LICENSE",
        "CONTRIBUTING.md",
        "apps/desktop/package.json",
        "apps/desktop/Cargo.lock",
        "apps/desktop/licenses/THIRD-PARTY-NOTICES.txt",
        "brand/forest/menu-bar-template.svg",
    }
    required.update(pinned)
    if not required.issubset({name for name, _, _ in items}):
        raise ValueError("Required build/notice sources missing")
    return commit, sorted(items)


def archive(ref, output):
    commit, items = collect(ref)
    manifest = {
        "source_commit": commit,
        "license_status": "MIT for original source; third-party rights require review",
        "files": [
            {"path": name, "sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data)}
            for name, _, data in items
        ],
    }
    payload = json.dumps(manifest, sort_keys=True, indent=2).encode() + b"\n"
    with (
        output.open("xb") as raw,
        gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as zipped,
        tarfile.open(fileobj=zipped, mode="w") as tar,
    ):
        for name, mode, data in items + [("SOURCE-MANIFEST.json", "100644", payload)]:
            entry = tarfile.TarInfo("Jargon-source/" + name)
            entry.size = len(data)
            entry.mtime = 0
            entry.mode = 0o755 if mode == "100755" else 0o644
            entry.uid = entry.gid = 0
            entry.uname = entry.gname = ""
            tar.addfile(entry, io.BytesIO(data))
    return {
        "commit": commit,
        "files": len(items),
        "archive_sha256": hashlib.sha256(output.read_bytes()).hexdigest(),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--ref", default="HEAD")
    parser.add_argument("--output", type=pathlib.Path, required=True)
    args = parser.parse_args()
    print(json.dumps(archive(args.ref, args.output), indent=2))
