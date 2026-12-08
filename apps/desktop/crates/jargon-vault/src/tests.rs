use super::*;
use std::cell::RefCell;
use tempfile::TempDir;

#[derive(Default)]
struct MemoryKeys(RefCell<std::collections::HashMap<String, VaultKey>>);
impl KeyStore for MemoryKeys {
    fn load(&self, id: &str) -> VaultResult<Option<VaultKey>> {
        Ok(self.0.borrow().get(id).cloned())
    }
    fn insert(&self, id: &str, key: &VaultKey) -> VaultResult<()> {
        if self.0.borrow().contains_key(id) {
            return Err(VaultError::KeyAlreadyExists);
        }
        self.0.borrow_mut().insert(id.into(), key.clone());
        Ok(())
    }
}
fn fixture() -> (TempDir, PathBuf, String, MemoryKeys) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profile.sqlcipher");
    (dir, path, Uuid::new_v4().to_string(), MemoryKeys::default())
}
fn err<T>(result: VaultResult<T>) -> VaultError {
    match result {
        Err(error) => error,
        Ok(_) => panic!("expected failure"),
    }
}
fn put(id: &str, revision: Option<u64>, text: &str) -> DocumentChange {
    DocumentChange::Put {
        kind: DocumentKind::Mapping,
        id: id.into(),
        expected_revision: revision,
        schema_version: 1,
        value: serde_json::json!({"expansion":text}),
    }
}
fn assert_encrypted(path: &Path, marker: &str) {
    let bytes = fs::read(path).unwrap();
    assert!(!bytes.starts_with(b"SQLite format 3"));
    assert!(!bytes
        .windows(marker.len())
        .any(|window| window == marker.as_bytes()));
}
#[test]
fn real_sqlcipher_reopens_private_independent_preferences_with_safe_defaults() {
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    assert!(vault.cipher_version().unwrap().starts_with("4.14.0"));
    let mut prefs = vault.preferences().unwrap();
    assert_eq!(prefs, Preferences::default());
    assert!(
        !prefs.context_enabled
            && !prefs.history_enabled
            && !prefs.open_at_login
            && !prefs.external_trigger
    );
    prefs.mode = Mode::Jargon;
    prefs.input_device_id = Some("private-device-marker".into());
    prefs.enhancement_level = EnhancementLevel::High;
    prefs.perspective = Perspective::Physician;
    prefs.style_rules.push(StyleRule {
        id: Uuid::new_v4().to_string(),
        body: "private-style-marker-438936".into(),
        enabled: true,
    });
    prefs.dictation_shortcut = "Control+Shift+Space".into();
    prefs.shortcut_behavior = ShortcutBehavior::Toggle;
    prefs.plain_shortcut = Some("Alt+P".into());
    prefs.prompt_shortcut = Some("Alt+J".into());
    vault.save_preferences(&prefs).unwrap();
    drop(vault);
    assert_encrypted(&path, "private-style-marker-438936");
    let plain = Connection::open(&path).unwrap();
    assert!(plain
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| row
            .get::<_, i64>(0))
        .is_err());
    drop(plain);
    let reopened = Vault::open(&path, &id, &keys).unwrap();
    assert_eq!(reopened.preferences().unwrap(), prefs);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
#[test]
fn missing_denied_and_wrong_keys_preserve_existing_vault() {
    let (_dir, path, id, keys) = fixture();
    drop(Vault::create_new(&path, &id, &keys).unwrap());
    let original = fs::read(&path).unwrap();
    assert_eq!(
        err(Vault::open(&path, &id, &MemoryKeys::default())),
        VaultError::MissingKey
    );
    struct Denied;
    impl KeyStore for Denied {
        fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
            Err(VaultError::KeychainLockedOrDenied)
        }
        fn insert(&self, _: &str, _: &VaultKey) -> VaultResult<()> {
            panic!("must not replace denied key")
        }
    }
    assert_eq!(
        err(Vault::open(&path, &id, &Denied)),
        VaultError::KeychainLockedOrDenied
    );
    let wrong = MemoryKeys::default();
    wrong
        .insert(&id, &VaultKey(Zeroizing::new([42; 32])))
        .unwrap();
    assert_eq!(
        err(Vault::open(&path, &id, &wrong)),
        VaultError::CorruptOrWrongKey
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    let missing = path.with_file_name("missing.sqlcipher");
    assert_eq!(
        err(Vault::open(&missing, &id, &keys)),
        VaultError::MissingVault
    );
    assert!(!missing.exists());
}
#[test]
fn corruption_future_schema_and_existing_create_never_replace_source() {
    let (_dir, path, id, keys) = fixture();
    let vault = Vault::create_new(&path, &id, &keys).unwrap();
    vault
        .conn
        .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    drop(vault);
    let original = fs::read(&path).unwrap();
    assert_eq!(
        err(Vault::open(&path, &id, &keys)),
        VaultError::FutureSchema(3)
    );
    assert_eq!(
        err(Vault::create_new(&path, &id, &keys)),
        VaultError::AlreadyExists
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    let mut corrupt = original;
    corrupt[4100] ^= 0x71;
    fs::write(&path, &corrupt).unwrap();
    assert_eq!(
        err(Vault::open(&path, &id, &keys)),
        VaultError::CorruptOrWrongKey
    );
    assert_eq!(fs::read(&path).unwrap(), corrupt);
}
#[test]
fn actual_migration_creates_encrypted_backup_and_restores_it_safely() {
    let (dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let mut prefs = vault.preferences().unwrap();
    prefs.context_share_route = Some("migration-marker-private".into());
    vault.save_preferences(&prefs).unwrap();
    vault
        .conn
        .execute_batch("DROP TABLE documents; PRAGMA user_version=1;")
        .unwrap();
    drop(vault);
    let mut migrated = Vault::open(&path, &id, &keys).unwrap();
    assert_eq!(migrated.preferences().unwrap(), prefs);
    let snapshots = managed_backups(&path).unwrap();
    assert_eq!(snapshots.len(), 1);
    assert_encrypted(&snapshots[0], "migration-marker-private");
    let backup_conn = connect(&snapshots[0], &keys.load(&id).unwrap().unwrap()).unwrap();
    assert_eq!(
        backup_conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap(),
        1
    );
    drop(backup_conn);
    let manual = dir.path().join("explicit-backup.sqlcipher");
    migrated.backup(&manual).unwrap();
    prefs.context_share_route = Some("newer-private-choice".into());
    migrated.save_preferences(&prefs).unwrap();
    assert!(managed_backups(&path).unwrap().is_empty());
    drop(migrated);
    assert_eq!(
        err(Vault::restore(&manual, &path, &id, &keys, false)),
        VaultError::Cancelled
    );
    let preserved = Vault::restore(&manual, &path, &id, &keys, true)
        .unwrap()
        .unwrap();
    assert!(preserved.exists());
    let restored = Vault::open(&path, &id, &keys).unwrap();
    assert_eq!(
        restored
            .preferences()
            .unwrap()
            .context_share_route
            .as_deref(),
        Some("migration-marker-private")
    );
    assert_encrypted(&manual, "migration-marker-private");
    assert_encrypted(&preserved, "newer-private-choice");
}
#[test]
fn invalid_restore_candidate_leaves_original_intact() {
    let (dir, path, id, keys) = fixture();
    let vault = Vault::create_new(&path, &id, &keys).unwrap();
    let bad = dir.path().join("bad.sqlcipher");
    vault.backup(&bad).unwrap();
    drop(vault);
    let bad_conn = connect(&bad, &keys.load(&id).unwrap().unwrap()).unwrap();
    bad_conn
        .execute("UPDATE preferences SET value='not-json'", [])
        .unwrap();
    drop(bad_conn);
    let before = fs::read(&path).unwrap();
    assert_eq!(
        err(Vault::restore(&bad, &path, &id, &keys, true)),
        VaultError::CorruptOrWrongKey
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}
#[test]
fn failed_migration_rolls_back_all_schema_changes_and_retains_encrypted_backup() {
    let (_dir, path, id, keys) = fixture();
    let vault = Vault::create_new(&path, &id, &keys).unwrap();
    // Inconsistent old schema produces a real CREATE TABLE conflict, never a fake result.
    vault.conn.pragma_update(None, "user_version", 1).unwrap();
    drop(vault);
    assert_eq!(
        err(Vault::open(&path, &id, &keys)),
        VaultError::MigrationFailed
    );
    for _ in 0..3 {
        assert_eq!(
            err(Vault::open(&path, &id, &keys)),
            VaultError::MigrationFailed
        );
    }
    let key = keys.load(&id).unwrap().unwrap();
    let mut conn = connect(&path, &key).unwrap();
    assert_eq!(
        conn.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap(),
        1
    );
    assert_eq!(managed_backups(&path).unwrap().len(), 3);
    assert_eq!(
        err(apply_migration(
            &mut conn,
            "CREATE TABLE staged(value TEXT); INVALID SQL",
            2
        )),
        VaultError::MigrationFailed
    );
    assert_eq!(
        conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name='staged'",
            [],
            |row| row.get::<_, u32>(0)
        )
        .unwrap(),
        0
    );
}
#[test]
fn document_batches_are_atomic_revision_guarded_bounded_and_encrypted() {
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let first = Uuid::new_v4().to_string();
    let second = Uuid::new_v4().to_string();
    vault
        .apply_documents(&[put(&first, None, "secret-mapping-original")])
        .unwrap();
    assert_eq!(
        err(vault.apply_documents(&[
            put(&second, None, "must-rollback"),
            put(&first, None, "conflict")
        ])),
        VaultError::Conflict
    );
    assert!(vault
        .get_document(DocumentKind::Mapping, &second)
        .unwrap()
        .is_none());
    vault
        .apply_documents(&[put(&first, Some(1), "secret-mapping-updated")])
        .unwrap();
    assert_eq!(
        vault
            .get_document(DocumentKind::Mapping, &first)
            .unwrap()
            .unwrap()
            .revision,
        2
    );
    assert_eq!(
        err(vault.apply_documents(&[put(&first, Some(2), &"x".repeat(MAX_DOCUMENT_BYTES))])),
        VaultError::InvalidInput
    );
    assert_eq!(
        vault
            .list_documents(DocumentKind::Mapping, 20, 0)
            .unwrap()
            .len(),
        1
    );
    assert!(vault.list_documents(DocumentKind::Mapping, 0, 0).is_err());
    vault
        .apply_documents(&[DocumentChange::Delete {
            kind: DocumentKind::Mapping,
            id: first.clone(),
            expected_revision: 2,
        }])
        .unwrap();
    assert!(vault
        .get_document(DocumentKind::Mapping, &first)
        .unwrap()
        .is_none());
    drop(vault);
    assert_encrypted(&path, "secret-mapping-original");
    assert_encrypted(&path, "secret-mapping-updated");
}
#[test]
fn actual_sqlite_disk_full_rolls_back_without_losing_settings() {
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let page_count: u32 = vault
        .conn
        .pragma_query_value(None, "page_count", |row| row.get(0))
        .unwrap();
    vault
        .conn
        .pragma_update(None, "max_page_count", page_count)
        .unwrap();
    let document = Uuid::new_v4().to_string();
    assert_eq!(
        err(vault.apply_documents(&[put(&document, None, &"Q".repeat(60_000))])),
        VaultError::DiskFull
    );
    assert!(vault
        .get_document(DocumentKind::Mapping, &document)
        .unwrap()
        .is_none());
    assert_eq!(vault.preferences().unwrap(), Preferences::default());
    drop(vault);
    assert_eq!(
        Vault::open(&path, &id, &keys)
            .unwrap()
            .preferences()
            .unwrap(),
        Preferences::default()
    );
}
#[test]
fn cancelled_reset_and_invalid_preferences_leave_existing_choices() {
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let mut prefs = vault.preferences().unwrap();
    prefs.perspective = Perspective::Founder;
    vault.save_preferences(&prefs).unwrap();
    assert_eq!(err(vault.reset_preferences(false)), VaultError::Cancelled);
    assert_eq!(vault.preferences().unwrap(), prefs);
    prefs.history_days = 99;
    assert_eq!(
        err(vault.save_preferences(&prefs)),
        VaultError::InvalidInput
    );
    assert_eq!(
        vault.preferences().unwrap().perspective,
        Perspective::Founder
    );
    vault.reset_preferences(true).unwrap();
    assert_eq!(vault.preferences().unwrap(), Preferences::default());
}
#[test]
fn old_preference_json_adopts_safe_new_shortcut_defaults() {
    let mut value = serde_json::to_value(Preferences::default()).unwrap();
    for field in [
        "dictation_shortcut",
        "shortcut_behavior",
        "cancel_shortcut",
        "contextual_source",
        "contextual_capture_enabled",
        "context_share_route",
        "command_review_before_insert",
        "input_device_id",
        "open_at_login",
    ] {
        value.as_object_mut().unwrap().remove(field);
    }
    assert_eq!(
        serde_json::from_value::<Preferences>(value.clone()).unwrap(),
        Preferences::default()
    );
    // Optional shortcut slots and the defaults generation read as "never
    // adopted" when absent, so the settings migration can fill them safely.
    for field in [
        "contextual_shortcut",
        "prompt_shortcut",
        "plain_shortcut",
        "shortcut_defaults_version",
    ] {
        value.as_object_mut().unwrap().remove(field);
    }
    let legacy = serde_json::from_value::<Preferences>(value).unwrap();
    assert!(legacy.contextual_shortcut.is_none() && legacy.prompt_shortcut.is_none());
    assert_eq!(legacy.shortcut_defaults_version, 0);
}
/// A profile saved with settings that are no longer stored still opens, keeps everything else,
/// and is written back without them; any other unknown setting is still refused.
#[test]
fn a_saved_profile_with_retired_settings_still_loads() {
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let mut saved = serde_json::to_value(Preferences::default()).unwrap();
    let fields = saved.as_object_mut().unwrap();
    fields.insert("speech_model_id".into(), "parakeet-v3".into());
    fields.insert("text_model_id".into(), "local-text-model".into());
    fields.insert("capability_discovery_enabled".into(), true.into());
    fields.insert("mode".into(), "jargon".into());
    vault
        .conn
        .execute(
            "UPDATE preferences SET value=?1 WHERE singleton=1",
            [saved.to_string()],
        )
        .unwrap();
    let loaded = vault.preferences().unwrap();
    assert_eq!(loaded.mode, Mode::Jargon);
    vault.save_preferences(&loaded).unwrap();
    let stored: String = vault
        .conn
        .query_row("SELECT value FROM preferences WHERE singleton=1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let stored: serde_json::Value = serde_json::from_str(&stored).unwrap();
    for retired in [
        "speech_model_id",
        "text_model_id",
        "capability_discovery_enabled",
    ] {
        assert!(stored.get(retired).is_none(), "{retired} was written back");
    }
    assert_eq!(stored["mode"], "jargon");
    let mut unknown = serde_json::to_value(Preferences::default()).unwrap();
    unknown
        .as_object_mut()
        .unwrap()
        .insert("not_a_setting".into(), true.into());
    assert!(Preferences::from_saved(&unknown.to_string()).is_err());
}
#[test]
fn new_installs_ship_non_colliding_shortcuts_at_the_current_generation() {
    let prefs = Preferences::default();
    assert_eq!(prefs.dictation_shortcut, "Control+Shift+Space");
    assert_eq!(prefs.prompt_shortcut.as_deref(), Some("Control+Shift+P"));
    assert_eq!(
        prefs.contextual_shortcut.as_deref(),
        Some("Control+Shift+C")
    );
    assert!(prefs.plain_shortcut.is_none());
    assert_eq!(
        prefs.shortcut_defaults_version,
        crate::SHORTCUT_DEFAULTS_VERSION
    );
    // The consent gate stays closed: only the key is registered by default.
    assert!(!prefs.contextual_capture_enabled);
}
#[test]
fn key_debug_redacted_and_lock_prevents_two_owners() {
    let (_dir, path, id, keys) = fixture();
    let vault = Vault::create_new(&path, &id, &keys).unwrap();
    assert_eq!(
        format!("{:?}", keys.load(&id).unwrap().unwrap()),
        "VaultKey([REDACTED])"
    );
    assert_eq!(err(Vault::open(&path, &id, &keys)), VaultError::Busy);
    drop(vault);
    assert!(Vault::open(&path, &id, &keys).is_ok());
}
#[test]
fn crash_during_transaction_recovers_original_encrypted_state() {
    const CHILD: &str = "JARGON_VAULT_CRASH_FIXTURE";
    if let Some(path) = std::env::var_os(CHILD) {
        let key = VaultKey(Zeroizing::new([7; 32]));
        let mut conn = connect(Path::new(&path), &key).unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch("CREATE TABLE unfinished_migration(value TEXT); PRAGMA user_version=999;")
            .unwrap();
        tx.execute("UPDATE preferences SET value=?1", ["crash-private-marker"])
            .unwrap();
        // No destructors: emulate process loss with an open transaction/journal.
        std::process::exit(73);
    }
    let (_dir, path, id, keys) = fixture();
    keys.insert(&id, &VaultKey(Zeroizing::new([7; 32])))
        .unwrap();
    drop(Vault::create_new(&path, &id, &keys).unwrap());
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("tests::crash_during_transaction_recovers_original_encrypted_state")
        .arg("--nocapture")
        .env(CHILD, &path)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(73));
    for entry in fs::read_dir(path.parent().unwrap()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            assert_encrypted(&path, "crash-private-marker");
        }
    }
    let reopened = Vault::open(&path, &id, &keys).unwrap();
    assert_eq!(reopened.preferences().unwrap(), Preferences::default());
    assert_eq!(
        reopened
            .conn
            .pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap(),
        2
    );
}
#[cfg(target_os = "macos")]
#[test]
#[ignore = "Explicit native Keychain test creates and deletes a unique dedicated test item"]
fn native_keychain_sqlcipher_smoke() {
    let (dir, path, id, _) = fixture();
    let service = format!("com.jargon.vault.test.{}", Uuid::new_v4());
    struct Cleanup {
        service: String,
        id: String,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = security_framework::passwords::delete_generic_password(&self.service, &self.id);
        }
    }
    let cleanup = Cleanup {
        service: service.clone(),
        id: id.clone(),
    };
    let keys = KeychainStore::new(service).unwrap();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let before = keys.load(&id).unwrap().unwrap();
    assert_eq!(
        err(keys.insert(&id, &VaultKey::random().unwrap())),
        VaultError::KeyAlreadyExists
    );
    assert_eq!(
        keys.load(&id).unwrap().unwrap().0.as_ref(),
        before.0.as_ref()
    );
    let mut prefs = vault.preferences().unwrap();
    prefs.context_share_route = Some("native-keychain-encryption-fixture".into());
    vault.save_preferences(&prefs).unwrap();
    drop(vault);
    let reopened = Vault::open(&path, &id, &keys).unwrap();
    assert_eq!(reopened.preferences().unwrap(), prefs);
    drop(reopened);
    assert_encrypted(&path, "native-keychain-encryption-fixture");
    drop(cleanup);
    assert!(keys.load(&id).unwrap().is_none());
    drop(dir);
}

#[test]
fn restore_preserves_old_sidecars_and_never_replays_them_into_replacement() {
    let (dir, path, id, keys) = fixture();
    let vault = Vault::create_new(&path, &id, &keys).unwrap();
    let backup = dir.path().join("snapshot.sqlcipher");
    vault.backup(&backup).unwrap();
    drop(vault);
    let journal = sidecar(&path, "-journal");
    fs::write(&journal, b"inert-synthetic-sidecar").unwrap();
    let original = Vault::restore(&backup, &path, &id, &keys, true)
        .unwrap()
        .unwrap();
    assert!(!journal.exists());
    assert!(sidecar(&original, "-journal").exists());
    assert!(Vault::open(&path, &id, &keys).is_ok());
}
#[cfg(unix)]
#[test]
fn symlink_paths_are_rejected_without_modifying_target() {
    let (dir, path, id, keys) = fixture();
    drop(Vault::create_new(&path, &id, &keys).unwrap());
    let alias = dir.path().join("symlink.sqlcipher");
    std::os::unix::fs::symlink(&path, &alias).unwrap();
    let original = fs::read(&path).unwrap();
    assert_eq!(
        err(Vault::open(&alias, &id, &keys)),
        VaultError::InvalidInput
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn generated_preference_contract_preserves_wire_names_and_closed_shape() {
    use ts_rs::TS;
    assert!(Perspective::decl().contains("software_engineer"));
    assert!(ShortcutBehavior::decl().contains("\"hold\""));
    assert!(Preferences::decl().contains("dictation_shortcut"));
    let schema = serde_json::to_value(schemars::schema_for!(Preferences)).unwrap();
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["history_enabled"]["default"], false);
}

#[test]
fn context_shortcut_setup_defaults_to_no_capture_and_rejects_invalid_keys() {
    let mut preferences = Preferences::default();
    assert!(!preferences.contextual_capture_enabled);
    assert_eq!(
        preferences.contextual_source,
        ContextualSource::ReadableText
    );
    for invalid in ["".to_string(), "x".repeat(129), "Alt+\0Space".to_string()] {
        preferences.contextual_shortcut = Some(invalid);
        assert_eq!(preferences.validate(), Err(VaultError::InvalidInput));
    }
    preferences.contextual_shortcut = Some("Control+Shift+Space".into());
    assert!(preferences.validate().is_ok());
}

#[test]
fn term_matching_is_off_by_default_and_only_takes_catalog_shaped_ids() {
    let legacy: Preferences = serde_json::from_str(r#"{"history_days":7}"#).unwrap();
    assert_eq!(legacy.meaning_model_id, None);
    assert_eq!(Preferences::default().meaning_model_id, None);
    let mut prefs = Preferences {
        meaning_model_id: Some("potion-base-8m-v1".into()),
        ..Preferences::default()
    };
    assert!(prefs.validate().is_ok());
    for invalid in ["", "Potion", "../x", "a\0b", &"a".repeat(65)] {
        prefs.meaning_model_id = Some(invalid.into());
        assert_eq!(prefs.validate(), Err(VaultError::InvalidInput));
    }
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    prefs.meaning_model_id = Some("potion-base-32m-v1".into());
    vault.save_preferences(&prefs).unwrap();
    drop(vault);
    assert_eq!(
        Vault::open(&path, &id, &keys)
            .unwrap()
            .preferences()
            .unwrap()
            .meaning_model_id
            .as_deref(),
        Some("potion-base-32m-v1")
    );
}

#[test]
fn a_modifier_only_dictation_chord_is_a_storable_preference() {
    let prefs = Preferences {
        dictation_shortcut: "Alt+Super".into(),
        ..Preferences::default()
    };
    assert!(prefs.validate().is_ok());
}

#[test]
fn old_preferences_keep_bindings_and_new_entries_are_optional_and_clearable() {
    let legacy: Preferences = serde_json::from_str(r#"{"dictation_shortcut":"Control+Shift+Space","contextual_shortcut":"Alt+C","shortcut_behavior":"toggle"}"#).unwrap();
    assert_eq!(legacy.dictation_shortcut, "Control+Shift+Space");
    assert_eq!(legacy.contextual_shortcut.as_deref(), Some("Alt+C"));
    assert_eq!(legacy.shortcut_behavior, ShortcutBehavior::Toggle);
    assert!(legacy.plain_shortcut.is_none() && legacy.prompt_shortcut.is_none());
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let mut prefs = legacy.clone();
    prefs.plain_shortcut = Some("Alt+P".into());
    prefs.prompt_shortcut = Some("Alt+J".into());
    vault.save_preferences(&prefs).unwrap();
    for invalid in ["".into(), "x".repeat(129), "Alt+\0".into()] {
        for plain in [true, false] {
            let mut bad = prefs.clone();
            if plain {
                bad.plain_shortcut = Some(invalid.clone());
            } else {
                bad.prompt_shortcut = Some(invalid.clone());
            }
            assert_eq!(vault.save_preferences(&bad), Err(VaultError::InvalidInput));
            assert_eq!(vault.preferences().unwrap(), prefs);
        }
    }
    vault.save_preferences(&legacy).unwrap();
    drop(vault);
    assert_eq!(
        Vault::open(&path, &id, &keys)
            .unwrap()
            .preferences()
            .unwrap(),
        legacy
    );
}
#[test]
fn custom_roles_persist_with_bounds_and_selection_must_reference_a_saved_role() {
    let (_dir, path, id, keys) = fixture();
    let mut vault = Vault::create_new(&path, &id, &keys).unwrap();
    let mut prefs = vault.preferences().unwrap();
    let role = |id: &str, name: &str| jargon_compose::CustomRole {
        id: id.into(),
        name: name.into(),
        prompt: "Name the tax year.\nAsk for filing status.".into(),
    };
    prefs.custom_roles = vec![role("tax", "Tax advisor"), role("grant", "Grant writer")];
    prefs.perspective = Perspective::Custom;
    prefs.custom_role_id = Some("grant".into());
    vault.save_preferences(&prefs).unwrap();
    let reopened = vault.preferences().unwrap();
    assert_eq!(reopened, prefs);
    assert_eq!(
        reopened.selected_custom_role().unwrap().name,
        "Grant writer"
    );
    let rejected = |mutate: &dyn Fn(&mut Preferences)| {
        let mut next = prefs.clone();
        mutate(&mut next);
        next.validate().is_err()
    };
    assert!(rejected(&|p| p.custom_role_id = None));
    assert!(rejected(&|p| p.custom_role_id = Some("missing".into())));
    assert!(rejected(&|p| p.custom_roles[1].id = "tax".into()));
    assert!(rejected(&|p| p.custom_roles[0].name = " ".into()));
    assert!(rejected(&|p| p.custom_roles[0].name = "x".repeat(61)));
    assert!(rejected(&|p| p.custom_roles[0].prompt = "x".repeat(4001)));
    assert!(rejected(&|p| p.custom_roles[0].id = "bad id".into()));
    assert!(rejected(
        &|p| p.custom_roles = (0..25).map(|i| role(&format!("r{i}"), "Role")).collect()
    ));
    let mut builtin = prefs.clone();
    builtin.perspective = Perspective::Lawyer;
    builtin.validate().unwrap();
    builtin.custom_role_id = None;
    builtin.validate().unwrap();
}
