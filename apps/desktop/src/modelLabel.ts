/** "Parakeet V3 INT8" -> "Parakeet": drop version and precision tags for display. */
const TECHNICAL = /^(v\d+(\.\d+)*|int\d+|fp\d+|q\d\w*|onnx|gguf)$/i;
export function friendlyModelName(name: string): string {
  const kept = name.split(/\s+/).filter((word) => !TECHNICAL.test(word));
  return kept.length > 0 ? kept.join(" ") : name;
}

/** "Parakeet V3 INT8" -> "Parakeet V3": only the precision tag is jargon; the version stays. */
const PRECISION = /^(int\d+|fp\d+|q\d\w*|onnx|gguf)$/i;
export function visibleModelName(name: string): string {
  const kept = name.split(/\s+/).filter((word) => !PRECISION.test(word));
  return kept.length > 0 ? kept.join(" ") : name;
}

/**
 * A provider's raw model id as a person would say it:
 * "claude-haiku-4-5" -> "Claude Haiku 4.5", "openai/gpt-6-luna" -> "GPT-6 luna".
 */
export function friendlyApiModel(id: string): string {
  const bare = (id.split("/").pop() ?? id)
    .replace(/-\d{4}-\d{2}-\d{2}$/, "")
    .replace(/-\d{8}$/, "");
  const claude =
    /^claude-(?:(\d+)-(\d+)-)?([a-z]+)(?:-(\d+)(?:-(\d+))?)?$/.exec(bare);
  if (claude) {
    const family = claude[3].charAt(0).toUpperCase() + claude[3].slice(1);
    const major = claude[1] ?? claude[4];
    const minor = claude[1] ? claude[2] : claude[5];
    return `Claude ${family}${major ? ` ${major}${minor ? `.${minor}` : ""}` : ""}`;
  }
  const gpt = /^gpt-([\d.o]+)(?:-(.+))?$/.exec(bare);
  if (gpt)
    return `GPT-${gpt[1]}${gpt[2] ? ` ${gpt[2].replace(/-/g, " ")}` : ""}`;
  return bare;
}
