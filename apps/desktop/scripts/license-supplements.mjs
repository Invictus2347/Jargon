import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import path from "node:path";

// Reviewed exact-package sources. Hash failures require review, never a fallback
// to another version or a generic SPDX license template.
const sources = {
  "npm:esrecurse@4.3.0": {
    file: "README.md",
    sha256: "a7007c78c9d9da690ef6cdb0e7a3427d05832edb00abd1f5a9882700d73be4ad",
    marker: "### License\n",
  },
  "npm:imurmurhash@0.1.4": {
    file: "README.md",
    sha256: "4491517f7deb68d0b2a3bb590e785e276a60f12448447a9650d0bd50161a101c",
    marker: "License (MIT)\n",
  },
  "cargo:whisper-rs-sys@0.15.0": {
    file: "whisper.cpp/LICENSE",
    sha256: "e562a2ddfaf8280537795ac5ecd34e3012b6582a147ef69ba6a6a5c08c84757d",
    component: "whisper.cpp (MIT)",
  },
};

const pinnedDirectory = new URL("../licenses/pinned/", import.meta.url);
const pinnedSources = JSON.parse(
  readFileSync(new URL("manifest.json", pinnedDirectory), "utf8"),
);

export function pinnedNotices(ecosystem, name, version) {
  return pinnedSources
    .filter(
      (source) =>
        source.ecosystem === ecosystem &&
        source.name === name &&
        source.version === version,
    )
    .map((source) => {
      for (const support of source.supporting_sources ?? []) {
        const supportingBytes = readFileSync(
          new URL(support.file, pinnedDirectory),
        );
        if (
          createHash("sha256").update(supportingBytes).digest("hex") !==
          support.sha256
        )
          throw new Error(
            `Pinned provenance changed: ${name}@${version}/${support.file}`,
          );
      }
      const bytes = readFileSync(new URL(source.file, pinnedDirectory));
      if (createHash("sha256").update(bytes).digest("hex") !== source.sha256)
        throw new Error(
          `Pinned notice source changed: ${name}@${version}/${source.file}`,
        );
      return {
        text:
          (source.attribution ? `${source.attribution}\n\n` : "") +
          bytes.toString("utf8"),
        label: source.evidence_class
          ? `${source.url}; ${source.evidence_class}`
          : source.url,
        provenance: source,
        reference: source.reference_only,
      };
    });
}

export function supplementalNotices(ecosystem, name, version, directory) {
  const source = sources[`${ecosystem}:${name}@${version}`];
  if (!source) return [];
  const bytes = readFileSync(path.join(directory, source.file));
  if (createHash("sha256").update(bytes).digest("hex") !== source.sha256)
    throw new Error(
      `Reviewed notice source changed: ${name}@${version}/${source.file}`,
    );
  const text = bytes.toString("utf8");
  const start = source.marker ? text.indexOf(source.marker) : 0;
  if (start < 0) throw new Error(`Missing reviewed license section: ${name}`);
  return [
    {
      text: text.slice(start),
      label: source.file,
      component: source.component,
    },
  ];
}
