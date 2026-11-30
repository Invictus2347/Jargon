import type { LibraryState } from "./mappingTypes";

export function resolveExportSelection(
  library: LibraryState | null,
  selectedIds: readonly string[],
) {
  const selected = new Set(selectedIds);
  const entries =
    library?.entries.filter((entry) => selected.has(entry.versionId)) ?? [];
  return {
    entries,
    valid:
      entries.length === selectedIds.length &&
      selected.size === selectedIds.length,
  };
}
