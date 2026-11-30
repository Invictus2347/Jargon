# jargon-vault

Encrypted local storage for one Jargon profile: preferences, library documents and optional text history. Each profile database is SQLCipher, keyed by a random 256-bit key held in the macOS Keychain. The pinned rusqlite build bundles SQLCipher and uses CommonCrypto; there is no system SQLite or plaintext fallback. Key material has no serialization or byte-export API, has a redacted `Debug`, and is zeroized on drop. SQLCipher still handles plaintext in process memory.

## Entry points

- `KeychainStore::new(service)` opens a dedicated Keychain namespace for vault keys. Keys are added atomically and never replaced; credentials belong in separate Keychain items.
- `Vault::create_new(path, profile_id, &keys)` creates a new profile and never overwrites a file. `Vault::open(...)` requires the existing file and key, checks SQLCipher, integrity and schema, and migrates only a supported older schema. A missing, locked or denied key never produces a plaintext replacement.
- `preferences`, `save_preferences` and `reset_preferences(confirmed)` read and write typed `Preferences` (defaults in `preferences.rs`). Unknown fields and invalid values are rejected; serde defaults let older saved objects adopt new fields. Resetting leaves documents and the key in place.
- `get_document`, `list_documents` and `apply_documents` store the `DocumentKind` namespaces with compare-and-swap revisions: a new `Put` expects no revision, updates and deletes need the exact current one, and a batch rolls back as a whole on conflict or error. Object, batch and total sizes are bounded.
- `backup(destination)` writes a consistent encrypted snapshot and refuses to overwrite. `Vault::restore(backup, path, profile_id, &keys, confirmed)` validates and stages the candidate first, then moves the original and its sidecars to a `before-restore-*` path and installs the staged database; the returned path names the preserved original.
- `history::HistoryStore` is the opt-in encrypted text history, bounded by age, rows and bytes, with list, read, delete, export and restore-to-review.

The caller owns consent, destination choice, schema validation of document contents and running blocking file and Keychain calls off the UI thread. `Vault` is `Send` but not `Sync`; wrap one in a mutex.

## Migrations and recovery

A migration first writes an encrypted backup beside the source, then changes the schema in one immediate transaction; a failure keeps both. At most three automatic backups are kept and they expire after 24 hours, enforced on open and by `purge_expired_backups()`. Any explicit preference or document change removes them first, so deleted rules do not survive in old snapshots. User-created backups are never removed by this policy.

A malformed, corrupt or future-schema vault stays on disk. Recovery is limited to retrying Keychain access, restoring a snapshot that matches the key, or creating a separate profile; lost keys cannot be recovered and nothing rotates keys or resets the database silently. A crash between the two restore renames can leave only the preserved original, so the host must offer recovery rather than create a new profile at that path.

## Testing

From `apps/desktop`, `cargo test --locked -p jargon-vault` runs against real bundled SQLCipher with synthetic keys and data, covering wrong keys, tampering, migration, restore, interrupted transactions, `SQLITE_FULL` and compare-and-swap rollback. Keychain denial is injected; default runs never touch the real Keychain. The ignored `tests::native_keychain_sqlcipher_smoke` creates, uses and deletes a unique Keychain item and needs an interactive session.

The SQLCipher BSD notice is in `licenses/SQLCipher.txt`.
