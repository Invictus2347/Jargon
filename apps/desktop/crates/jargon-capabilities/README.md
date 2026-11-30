# jargon-capabilities

Registry of destination capabilities (commands and skills a rewrite may suggest), stored in the vault. Discovery reads project and personal skill directories without following links or executing anything; manual entries and discovered descriptors are validated before they are stored.

Entry points: `RegistryRepository` (destinations, rows, add, remove, discovery switches), `discover_project`, `discover_personal`, `read_skill_for_review`, `decode_manifest`, `validate_descriptor` and `availability`. Exported types are generated into the desktop contracts by `bun run contracts:generate`.

## Testing

`cargo test --locked -p jargon-capabilities` from `apps/desktop`. `tests/registry.rs` and `tests/personal.rs` build synthetic directory trees, including links, FIFOs and oversized files.
