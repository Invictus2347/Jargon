# jargon-mappings

Deterministic personal mappings: a spoken phrase becomes fixed text, with aliases, versions and domain scoping. No model, network or insertion authority.

Entry points: `MappingRepository` (load, save, import, delete, history, restore) persists through `jargon-vault`; `LibraryState::freeze` produces a `FrozenLibrary` whose `resolve` and `resolve_with_cancel` apply mappings outside protected ranges; `preview_import`, `select_import` and `export_library` handle JSON and CSV portability; `authoring_warnings` flags conflicts while editing.

## Testing

`cargo test --locked -p jargon-mappings` from `apps/desktop`. Tests use synthetic libraries and an encrypted vault in a temporary directory.
