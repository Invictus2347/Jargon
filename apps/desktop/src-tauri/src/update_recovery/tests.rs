use super::*;
use jargon_vault::{
    history::*, DocumentChange, DocumentKind, KeyStore, Vault, VaultKey, VaultResult,
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Mutex},
};
const PROFILE: &str = "d1c006c0-09bb-471a-85f3-400836ac85d9";
const MARKER: &str = "synthetic-private-updater-329847";
#[derive(Default)]
struct Keys(Mutex<Option<VaultKey>>);
impl KeyStore for Keys {
    fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn insert(&self, _: &str, key: &VaultKey) -> VaultResult<()> {
        *self.0.lock().unwrap() = Some(key.clone());
        Ok(())
    }
}
struct Clock;
impl HistoryClock for Clock {
    fn sample(&self) -> HistoryResult<HistoryClockSample> {
        Ok(HistoryClockSample {
            wall_ms: 8_640_000_000,
            monotonic_ms: 0,
        })
    }
}
fn policy() -> HistoryPolicy {
    HistoryPolicy {
        enabled: true,
        ..Default::default()
    }
}
struct FixtureVerifier;
impl AppVerifier for FixtureVerifier {
    fn verify(&self, path: &Path, expected: &AppIdentity) -> Result<()> {
        if fs::read_to_string(path.join("build"))? == expected.build.to_string() {
            Ok(())
        } else {
            Err(UpdateError::Identity)
        }
    }
}
struct Fixture {
    _tmp: tempfile::TempDir,
    layout: UpdateLayout,
    keys: Keys,
    trust: UpdateTrust,
    key: Ed25519KeyPair,
    manifest: ReleaseManifest,
    archive: std::path::PathBuf,
}
impl Fixture {
    fn new(history: bool) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let state = root.join("updates");
        new_directory(&state).unwrap();
        let app = root.join("Jargon.app");
        new_directory(&app).unwrap();
        fs::write(app.join("build"), b"1").unwrap();
        let layout = UpdateLayout::checked(
            state,
            app,
            root.join("personal.db"),
            root.join("history.sqlcipher"),
        )
        .unwrap();
        let keys = Keys::default();
        let mut personal = Vault::create_new(&layout.personal, PROFILE, &keys).unwrap();
        personal
            .apply_documents(&[DocumentChange::Put {
                kind: DocumentKind::Mapping,
                id: PROFILE.into(),
                expected_revision: None,
                schema_version: 1,
                value: serde_json::json!({"text":MARKER}),
            }])
            .unwrap();
        drop(personal);
        if history {
            let mut h = HistoryStore::open(&layout.history, PROFILE, &keys, policy(), &Clock)
                .unwrap()
                .unwrap();
            let gen = h.list(0, 100, &Clock).unwrap().status.generation;
            h.save_completed(
                &CompletedHistoryRevision {
                    identity: HistoryRevisionIdentity {
                        session_id: PROFILE.into(),
                        generation: 1,
                        revision_id: 1,
                    },
                    source: HistorySource::CapturedSpeech,
                    revision_kind: HistoryRevisionKind::Original,
                    source_revision: None,
                    restored_from_history_id: None,
                    completed_at_ms: 8_640_000_000,
                    screenshot: false,
                    text: MARKER.into(),
                },
                gen,
                &Clock,
                || true,
            )
            .unwrap();
        }
        let archive = root.join("release.tar.gz");
        let output = fs::File::create(&archive).unwrap();
        let encoder = flate2::write::GzEncoder::new(output, flate2::Compression::default());
        let mut tar = tar::Builder::new(encoder);
        let mut hdr = tar::Header::new_gnu();
        hdr.set_size(1);
        hdr.set_mode(0o644);
        hdr.set_cksum();
        tar.append_data(&mut hdr, "Jargon.app/build", &b"2"[..])
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let pkcs = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(pkcs.as_ref()).unwrap();
        let mut public = [0; 32];
        public.copy_from_slice(key.public_key().as_ref());
        let trust = UpdateTrust {
            keys: vec![ReleaseKey {
                id: "fixture".into(),
                ed25519: public,
                first_build: 2,
                last_build: 9,
                revoked: false,
            }],
            developer_team_id: Some("FIXTURE123".into()),
            channel: "stable".into(),
            helper_admitted: true,
        };
        let manifest = ReleaseManifest {
            schema_version: 1,
            version: "0.2.0".into(),
            build: 2,
            bundle_id: BUNDLE_ID.into(),
            architecture: "aarch64-apple-darwin".into(),
            channel: "stable".into(),
            artifact_url: format!(
                "{TRUSTED_RELEASE_PREFIX}v0.2.0/Jargon-0.2.0-macos-aarch64.tar.gz"
            ),
            artifact_bytes: fs::metadata(&archive).unwrap().len(),
            expanded_bytes: 1,
            artifact_sha256: sha256(&fs::read(&archive).unwrap()),
            developer_team_id: "FIXTURE123".into(),
            source_build_min: 1,
            stores: StoreKind::ALL
                .iter()
                .map(|kind| StoreUpgrade {
                    kind: *kind,
                    source_schema_min: 2,
                    source_schema_max: 2,
                    target_schema: 2,
                })
                .collect(),
            rollback_min_build: 1,
        };
        Self {
            _tmp: tmp,
            layout,
            keys,
            trust,
            key,
            manifest,
            archive,
        }
    }
    fn current(&self) -> BuildCompatibility {
        BuildCompatibility {
            version: "0.1.0".into(),
            build: 1,
            stores: StoreKind::ALL
                .iter()
                .map(|kind| StoreVersion {
                    kind: *kind,
                    schema_min: 2,
                    schema_max: 2,
                    active_schema: 2,
                })
                .collect(),
            accepted_build_floor: 1,
        }
    }
    fn signed(&self) -> Vec<u8> {
        let json = serde_json::to_string(&self.manifest).unwrap();
        let sig = self.key.sign(json.as_bytes());
        serde_json::to_vec(&SignedRelease {
            key_id: "fixture".into(),
            manifest_json: json,
            signature_hex: sig.as_ref().iter().map(|b| format!("{b:02x}")).collect(),
        })
        .unwrap()
    }
    fn stage(&self) -> UpdateTransaction {
        UpdateTransaction::stage(
            &self.layout,
            &self.signed(),
            &self.archive,
            &self.trust,
            self.current(),
            u64::MAX,
            &AtomicBool::new(false),
            &FixtureVerifier,
        )
        .unwrap()
    }
    fn checkpoint(&self, txn: &mut UpdateTransaction) {
        txn.checkpoint(
            &self.layout,
            &AtomicBool::new(false),
            |kind, dest| {
                let path = self.layout.store(kind);
                if !path.exists() {
                    return Ok(None);
                }
                match kind {
                    StoreKind::Personal => {
                        let store = Vault::open(path, PROFILE, &self.keys).unwrap();
                        store.backup(dest).unwrap();
                        drop(store);
                    }
                    StoreKind::History => {
                        let store = HistoryStore::open(path, PROFILE, &self.keys, policy(), &Clock)
                            .unwrap()
                            .unwrap();
                        assert_eq!(store.schema_version().unwrap(), 2);
                        store.backup(dest).unwrap();
                        drop(store);
                    }
                }
                Ok(Some(VaultCheckpoint {
                    source_digest: hash_file(path, MAX_VAULT_BYTES, &AtomicBool::new(false))?,
                    schema: 2,
                }))
            },
            |kind, path, target| {
                match kind {
                    StoreKind::Personal => {
                        drop(Vault::open(path, PROFILE, &self.keys).unwrap());
                    }
                    StoreKind::History => {
                        drop(
                            HistoryStore::open(path, PROFILE, &self.keys, policy(), &Clock)
                                .unwrap(),
                        );
                    }
                }
                Ok(target)
            },
        )
        .unwrap();
    }
    fn prove_data(&self) {
        let p = Vault::open(&self.layout.personal, PROFILE, &self.keys).unwrap();
        assert_eq!(
            p.get_document(DocumentKind::Mapping, PROFILE)
                .unwrap()
                .unwrap()
                .value["text"],
            MARKER
        );
        drop(p);
        if self.layout.history.exists() {
            let mut h =
                HistoryStore::open(&self.layout.history, PROFILE, &self.keys, policy(), &Clock)
                    .unwrap()
                    .unwrap();
            assert_eq!(h.list(0, 100, &Clock).unwrap().entries.len(), 1);
        }
    }
}
fn helper(
    f: &Fixture,
    t: &mut UpdateTransaction,
    op: HelperOperation,
    step: &dyn Fn(&str) -> Result<()>,
) -> Result<()> {
    let req = t.handoff(op, &f.trust)?;
    let receipt = t.run_helper(
        &f.layout,
        &req,
        &f.trust,
        &AtomicBool::new(false),
        &FixtureVerifier,
        step,
    )?;
    t.verify_receipt(&req, &receipt)
}
#[test]
fn actual_two_store_upgrade_health_rollback_preserves_newer() {
    let f = Fixture::new(true);
    let mut t = f.stage();
    f.checkpoint(&mut t);
    helper(&f, &mut t, HelperOperation::Apply, &|_| Ok(())).unwrap();
    assert_eq!(t.journal.phase, UpdatePhase::AwaitingHealth);
    f.prove_data();
    t.acknowledge_health(
        &f.layout,
        &AppIdentity {
            bundle_id: BUNDLE_ID.into(),
            version: "0.2.0".into(),
            build: 2,
            developer_team_id: "FIXTURE123".into(),
            notarized: true,
        },
        &[
            (StoreKind::Personal, Some(2)),
            (StoreKind::History, Some(2)),
        ],
        &FixtureVerifier,
        &AtomicBool::new(false),
    )
    .unwrap();
    helper(&f, &mut t, HelperOperation::Recover, &|_| Ok(())).unwrap();
    f.prove_data();
    assert!(t.directory().join("failed-personal.sqlcipher").exists());
    assert!(t.directory().join("failed-history.sqlcipher").exists());
    assert_eq!(
        fs::read(f.layout.installed_app.join("build")).unwrap(),
        b"1"
    );
    for e in fs::read_dir(t.directory()).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            assert!(!fs::read(p)
                .unwrap()
                .windows(MARKER.len())
                .any(|w| w == MARKER.as_bytes()));
        }
    }
}
#[test]
fn each_replacement_crash_recovers_all_stores() {
    for point in [
        "before_app_save",
        "app_saved",
        "app_replaced",
        "personal_saved",
        "personal_replaced",
        "history_saved",
        "history_replaced",
        "awaiting_health",
    ] {
        let f = Fixture::new(true);
        let mut t = f.stage();
        f.checkpoint(&mut t);
        assert_eq!(
            helper(
                &f,
                &mut t,
                HelperOperation::Apply,
                &|step| if step == point {
                    Err(UpdateError::RecoveryRequired)
                } else {
                    Ok(())
                }
            ),
            Err(UpdateError::RecoveryRequired)
        );
        let mut loaded = UpdateTransaction::load(&f.layout, &t.journal.token).unwrap();
        helper(&f, &mut loaded, HelperOperation::Recover, &|_| Ok(())).unwrap();
        f.prove_data();
        assert_eq!(loaded.journal.phase, UpdatePhase::RolledBack);
    }
}
#[test]
fn each_rollback_crash_is_idempotent() {
    for point in [
        "failed_app_preserved",
        "previous_app_restored",
        "failed_personal_preserved",
        "previous_personal_restored",
        "failed_history_preserved",
        "previous_history_restored",
    ] {
        let f = Fixture::new(true);
        let mut t = f.stage();
        f.checkpoint(&mut t);
        helper(&f, &mut t, HelperOperation::Apply, &|_| Ok(())).unwrap();
        assert!(helper(
            &f,
            &mut t,
            HelperOperation::Recover,
            &|step| if step == point {
                Err(UpdateError::RecoveryRequired)
            } else {
                Ok(())
            }
        )
        .is_err());
        let mut loaded = UpdateTransaction::load(&f.layout, &t.journal.token).unwrap();
        helper(&f, &mut loaded, HelperOperation::Recover, &|_| Ok(())).unwrap();
        f.prove_data();
    }
}
#[test]
fn absent_history_is_explicit_and_new_file_conflicts() {
    let f = Fixture::new(false);
    let mut t = f.stage();
    f.checkpoint(&mut t);
    fs::write(&f.layout.history, b"unexpected").unwrap();
    assert_eq!(
        helper(&f, &mut t, HelperOperation::Apply, &|_| Ok(())),
        Err(UpdateError::Conflict)
    );
    assert_eq!(
        fs::read(f.layout.installed_app.join("build")).unwrap(),
        b"1"
    );
}
#[test]
fn all_store_manifest_required_and_signature_origin_floor_enforced() {
    let mut f = Fixture::new(true);
    assert!(verify_manifest(&f.signed(), &f.trust, &f.current()).is_ok());
    f.manifest.stores.pop();
    assert!(matches!(
        verify_manifest(&f.signed(), &f.trust, &f.current()),
        Err(UpdateError::IncompatibleSchema)
    ));
    f.manifest.stores.push(StoreUpgrade {
        kind: StoreKind::History,
        source_schema_min: 2,
        source_schema_max: 2,
        target_schema: 2,
    });
    f.manifest.artifact_url.push_str("?mirror=evil");
    assert!(matches!(
        verify_manifest(&f.signed(), &f.trust, &f.current()),
        Err(UpdateError::WrongOrigin)
    ));
    f.manifest.artifact_url = f.manifest.artifact_url.split('?').next().unwrap().into();
    f.manifest.build = 1;
    assert!(matches!(
        verify_manifest(&f.signed(), &f.trust, &f.current()),
        Err(UpdateError::Downgrade)
    ));
    f.manifest.build = 2;
    let mut envelope: SignedRelease = serde_json::from_slice(&f.signed()).unwrap();
    envelope.manifest_json.push(' ');
    assert!(matches!(
        verify_manifest(
            &serde_json::to_vec(&envelope).unwrap(),
            &f.trust,
            &f.current()
        ),
        Err(UpdateError::Signature)
    ));
    envelope.signature_hex = "é".repeat(64);
    assert!(matches!(
        verify_manifest(
            &serde_json::to_vec(&envelope).unwrap(),
            &f.trust,
            &f.current()
        ),
        Err(UpdateError::Signature)
    ));
    f.trust.keys[0].revoked = true;
    assert!(matches!(
        verify_manifest(&f.signed(), &f.trust, &f.current()),
        Err(UpdateError::Signature)
    ));
}
#[test]
fn disk_cancel_sidecar_and_store_mutation_stop_before_replacement() {
    let f = Fixture::new(true);
    assert!(matches!(
        UpdateTransaction::stage(
            &f.layout,
            &f.signed(),
            &f.archive,
            &f.trust,
            f.current(),
            0,
            &AtomicBool::new(false),
            &FixtureVerifier
        ),
        Err(UpdateError::DiskFull)
    ));
    assert!(matches!(
        UpdateTransaction::stage(
            &f.layout,
            &f.signed(),
            &f.archive,
            &f.trust,
            f.current(),
            u64::MAX,
            &AtomicBool::new(true),
            &FixtureVerifier
        ),
        Err(UpdateError::Cancelled)
    ));
    let mut t = f.stage();
    f.checkpoint(&mut t);
    fs::write(
        f.layout.history.with_file_name("history.sqlcipher-wal"),
        b"pending",
    )
    .unwrap();
    assert_eq!(
        helper(&f, &mut t, HelperOperation::Apply, &|_| Ok(())),
        Err(UpdateError::Conflict)
    );
}
#[test]
fn stale_worker_never_acquires_current_authority() {
    let c = UpdateController::default();
    let stale = c.admit(0, UpdateCommand::StageOffline {}).unwrap();
    let cancel = c.admit(1, UpdateCommand::Cancel {}).unwrap();
    assert!(matches!(c.execute(stale), Err(UpdateError::Cancelled)));
    assert!(!c.execute(cancel).unwrap().qualified);
}
#[test]
fn helper_nonce_is_single_use_and_receipt_bound() {
    let f = Fixture::new(true);
    let mut t = f.stage();
    f.checkpoint(&mut t);
    let req = t.handoff(HelperOperation::Apply, &f.trust).unwrap();
    let mut receipt = t
        .run_helper(
            &f.layout,
            &req,
            &f.trust,
            &AtomicBool::new(false),
            &FixtureVerifier,
            &|_| Ok(()),
        )
        .unwrap();
    assert!(matches!(
        t.run_helper(
            &f.layout,
            &req,
            &f.trust,
            &AtomicBool::new(false),
            &FixtureVerifier,
            &|_| Ok(())
        ),
        Err(UpdateError::HelperRejected)
    ));
    receipt.nonce = "other".into();
    assert_eq!(
        t.verify_receipt(&req, &receipt),
        Err(UpdateError::HelperRejected)
    );
}
#[test]
fn restart_is_distinct_from_healthy() {
    struct Restart(Mutex<bool>);
    impl RestartAdapter for Restart {
        fn restart(&self, _: &Path, _: &AppIdentity) -> Result<()> {
            *self.0.lock().unwrap() = true;
            Ok(())
        }
    }
    let f = Fixture::new(true);
    let mut t = f.stage();
    f.checkpoint(&mut t);
    helper(&f, &mut t, HelperOperation::Apply, &|_| Ok(())).unwrap();
    let restart = Restart(Mutex::new(false));
    t.restart_after_apply(&f.layout, &FixtureVerifier, &restart)
        .unwrap();
    assert!(*restart.0.lock().unwrap());
    assert_eq!(t.journal.phase, UpdatePhase::AwaitingHealth);
}
#[test]
#[ignore = "subprocess fixture entry only"]
fn abrupt_helper_child() {
    let root = std::path::PathBuf::from(std::env::var("JARGON_UPDATE_FIXTURE_ROOT").unwrap());
    let token = std::env::var("JARGON_UPDATE_FIXTURE_TOKEN").unwrap();
    let point = std::env::var("JARGON_UPDATE_FIXTURE_CRASH").unwrap();
    let public: Vec<u8> =
        serde_json::from_str(&std::env::var("JARGON_UPDATE_FIXTURE_PUBLIC_KEY").unwrap()).unwrap();
    let trust = UpdateTrust {
        keys: vec![ReleaseKey {
            id: "fixture".into(),
            ed25519: public.try_into().unwrap(),
            first_build: 2,
            last_build: 9,
            revoked: false,
        }],
        developer_team_id: Some("FIXTURE123".into()),
        channel: "stable".into(),
        helper_admitted: true,
    };
    let layout = UpdateLayout::checked(
        root.join("updates"),
        root.join("Jargon.app"),
        root.join("personal.db"),
        root.join("history.sqlcipher"),
    )
    .unwrap();
    let mut t = UpdateTransaction::load(&layout, &token).unwrap();
    let request = t.handoff(HelperOperation::Apply, &trust).unwrap();
    t.run_helper(
        &layout,
        &request,
        &trust,
        &AtomicBool::new(false),
        &FixtureVerifier,
        &|step| {
            if step == point {
                std::process::exit(79);
            }
            Ok(())
        },
    )
    .unwrap();
    panic!("crash point not reached");
}
#[test]
fn process_death_between_all_store_swaps_recovers_ciphertext() {
    for point in [
        "app_saved",
        "app_replaced",
        "personal_saved",
        "personal_replaced",
        "history_saved",
        "history_replaced",
    ] {
        let f = Fixture::new(true);
        let mut t = f.stage();
        f.checkpoint(&mut t);
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "update_recovery::tests::abrupt_helper_child",
                "--ignored",
                "--nocapture",
            ])
            .env(
                "JARGON_UPDATE_FIXTURE_ROOT",
                f.layout.installed_app.parent().unwrap(),
            )
            .env("JARGON_UPDATE_FIXTURE_TOKEN", &t.journal.token)
            .env("JARGON_UPDATE_FIXTURE_CRASH", point)
            .env(
                "JARGON_UPDATE_FIXTURE_PUBLIC_KEY",
                serde_json::to_string(&f.trust.keys[0].ed25519.to_vec()).unwrap(),
            )
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(79));
        let mut loaded = UpdateTransaction::load(&f.layout, &t.journal.token).unwrap();
        helper(&f, &mut loaded, HelperOperation::Recover, &|_| Ok(())).unwrap();
        f.prove_data();
    }
}
#[test]
fn migration_failure_keeps_checkpoint_and_original_stores() {
    let f = Fixture::new(true);
    let mut t = f.stage();
    let before = fs::read(&f.layout.personal).unwrap();
    let result = t.checkpoint(
        &f.layout,
        &AtomicBool::new(false),
        |kind, path| {
            if kind == StoreKind::Personal {
                Vault::open(&f.layout.personal, PROFILE, &f.keys)
                    .unwrap()
                    .backup(path)
                    .unwrap();
                Ok(Some(VaultCheckpoint {
                    schema: 2,
                    source_digest: sha256(&before),
                }))
            } else {
                Ok(None)
            }
        },
        |_, _, _| Err(UpdateError::IncompatibleSchema),
    );
    assert_eq!(result, Err(UpdateError::IncompatibleSchema));
    assert!(t.directory().join("checkpoint-personal.sqlcipher").exists());
    assert!(!t.directory().join("candidate-personal.sqlcipher").exists());
    assert_eq!(fs::read(&f.layout.personal).unwrap(), before);
    f.prove_data();
}
#[test]
fn tampered_artifact_and_archive_links_are_rejected_before_install() {
    let mut f = Fixture::new(true);
    let original = fs::read(&f.archive).unwrap();
    fs::write(&f.archive, b"corrupt").unwrap();
    assert!(matches!(
        UpdateTransaction::stage(
            &f.layout,
            &f.signed(),
            &f.archive,
            &f.trust,
            f.current(),
            u64::MAX,
            &AtomicBool::new(false),
            &FixtureVerifier
        ),
        Err(UpdateError::HashMismatch)
    ));
    fs::write(&f.archive, original).unwrap();
    let encoder = flate2::write::GzEncoder::new(
        fs::File::create(&f.archive).unwrap(),
        flate2::Compression::default(),
    );
    let mut tar = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    header.set_link_name("/Applications").unwrap();
    header.set_cksum();
    tar.append_data(&mut header, "Jargon.app/escape", &b""[..])
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap();
    f.manifest.artifact_bytes = fs::metadata(&f.archive).unwrap().len();
    f.manifest.artifact_sha256 = sha256(&fs::read(&f.archive).unwrap());
    assert!(matches!(
        UpdateTransaction::stage(
            &f.layout,
            &f.signed(),
            &f.archive,
            &f.trust,
            f.current(),
            u64::MAX,
            &AtomicBool::new(false),
            &FixtureVerifier
        ),
        Err(UpdateError::UnsafePath)
    ));
    f.prove_data();
}
impl NativeUpdateDriver for Fixture {
    fn layout(&self) -> &UpdateLayout {
        &self.layout
    }
    fn trust(&self) -> &UpdateTrust {
        &self.trust
    }
    fn current(&self) -> BuildCompatibility {
        Fixture::current(self)
    }
    fn verifier(&self) -> &dyn AppVerifier {
        &FixtureVerifier
    }
    fn read_offline_release(&mut self, _: &AtomicBool) -> Result<OfflineRelease> {
        Ok(OfflineRelease {
            envelope: self.signed(),
            archive: self.archive.clone(),
            available_bytes: u64::MAX,
        })
    }
    fn checkpoint_all(&mut self, t: &mut UpdateTransaction, _: &AtomicBool) -> Result<()> {
        self.checkpoint(t);
        Ok(())
    }
    fn run_closed_helper(
        &mut self,
        t: &mut UpdateTransaction,
        r: &HelperRequest,
        c: &AtomicBool,
    ) -> Result<HelperReceipt> {
        t.run_helper(&self.layout, r, &self.trust, c, &FixtureVerifier, &|_| {
            Ok(())
        })
    }
}
#[test]
fn native_backend_controller_runs_explicit_all_store_transaction() {
    let c = UpdateController::new(Box::new(TransactionBackend::new(Fixture::new(true))));
    let mut v = c.get().unwrap();
    assert!(v.qualified);
    let a = c.admit(v.epoch, UpdateCommand::StageOffline {}).unwrap();
    v = c.execute(a).unwrap();
    let token = v.preview.as_ref().unwrap().token.clone();
    let a = c
        .admit(
            v.epoch,
            UpdateCommand::PrepareCheckpoint {
                token: token.clone(),
            },
        )
        .unwrap();
    v = c.execute(a).unwrap();
    assert_eq!(v.preview.as_ref().unwrap().phase, UpdatePhase::Checkpointed);
    let a = c
        .admit(
            v.epoch,
            UpdateCommand::Apply {
                token: token.clone(),
            },
        )
        .unwrap();
    v = c.execute(a).unwrap();
    assert_eq!(
        v.preview.as_ref().unwrap().phase,
        UpdatePhase::AwaitingHealth
    );
    let a = c.admit(v.epoch, UpdateCommand::Recover { token }).unwrap();
    v = c.execute(a).unwrap();
    assert_eq!(v.preview.unwrap().phase, UpdatePhase::RolledBack);
}

#[test]
fn urgent_cancel_captures_current_epoch_while_worker_is_pending() {
    let c = UpdateController::default();
    let worker = c.admit(0, UpdateCommand::StageOffline {}).unwrap();
    // Renderer still has epoch0 until the stage result arrives.
    let cancel = c.admit(0, UpdateCommand::Cancel {}).unwrap();
    assert!(matches!(c.execute(worker), Err(UpdateError::Cancelled)));
    assert_eq!(c.execute(cancel).unwrap().epoch, 2);
}
#[test]
#[ignore = "requires separately built update-fixture-helper executable; never an installed app"]
fn standalone_helper_executable_replaces_both_stores_and_recovers() {
    let binary =
        std::env::var("JARGON_UPDATE_FIXTURE_HELPER").expect("explicit fixture helper path");
    let f = Fixture::new(true);
    let root = f.layout.installed_app.parent().unwrap();
    fs::write(
        root.join(".jargon-update-fixture"),
        uuid::Uuid::new_v4().to_string(),
    )
    .unwrap();
    fs::write(
        root.join("fixture-trust.json"),
        serde_json::to_vec(&serde_json::json!({"public_key":f.trust.keys[0].ed25519.to_vec()}))
            .unwrap(),
    )
    .unwrap();
    let mut transaction = f.stage();
    f.checkpoint(&mut transaction);
    record_active(&f.layout, &transaction.journal.token).unwrap();
    for operation in [HelperOperation::Apply, HelperOperation::Recover] {
        let request = transaction.handoff(operation, &f.trust).unwrap();
        durable_file(
            &transaction.directory().join("request.json"),
            &serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        let status = std::process::Command::new(&binary)
            .args([
                "--fixture-root",
                root.to_str().unwrap(),
                "--transaction",
                &transaction.journal.token,
            ])
            .status()
            .unwrap();
        assert!(status.success());
        transaction = UpdateTransaction::load(&f.layout, &transaction.journal.token).unwrap();
        let receipt: HelperReceipt =
            read_bounded_json(&transaction.directory().join("receipt.json"), 4096).unwrap();
        transaction.verify_receipt(&request, &receipt).unwrap();
        assert_eq!(
            transaction.journal.phase,
            if operation == HelperOperation::Apply {
                UpdatePhase::AwaitingHealth
            } else {
                UpdatePhase::RolledBack
            }
        );
        assert_eq!(
            fs::read_to_string(root.join("restart-observed.json")).unwrap(),
            if operation == HelperOperation::Apply {
                "2"
            } else {
                "1"
            }
        );
        f.prove_data();
    }
    assert!(transaction
        .directory()
        .join("failed-personal.sqlcipher")
        .exists());
    assert!(transaction
        .directory()
        .join("failed-history.sqlcipher")
        .exists());
    clear_active(&f.layout, &transaction.journal.token).unwrap();
    assert!(active_token(&f.layout).unwrap().is_none());
}
#[test]
fn active_pointer_and_cancel_preserve_checkpoints_without_startup_block() {
    let c = UpdateController::new(Box::new(TransactionBackend::new(Fixture::new(true))));
    let a = c.admit(0, UpdateCommand::StageOffline {}).unwrap();
    let view = c.execute(a).unwrap();
    let token = view.preview.unwrap().token;
    let a = c
        .admit(view.epoch, UpdateCommand::PrepareCheckpoint { token })
        .unwrap();
    let view = c.execute(a).unwrap();
    let a = c.admit(view.epoch, UpdateCommand::Cancel {}).unwrap();
    assert!(c.execute(a).unwrap().preview.is_none());
}

#[test]
fn helper_waits_for_parent_exit_and_excludes_concurrent_helpers() {
    let f = Fixture::new(true);
    let mut transaction = f.stage();
    f.checkpoint(&mut transaction);
    let request = transaction
        .handoff(HelperOperation::Apply, &f.trust)
        .unwrap();
    durable_file(
        &transaction.directory().join("request.json"),
        &serde_json::to_vec(&request).unwrap(),
    )
    .unwrap();
    let lease = HelperLease::acquire(&f.layout).unwrap();
    assert!(matches!(
        HelperLease::acquire(&f.layout),
        Err(UpdateError::Conflict)
    ));
    drop(lease);
    let journal_path = transaction.directory().join("journal.json");
    let request_path = transaction.directory().join("request.json");
    let before_journal = fs::read(&journal_path).unwrap();
    let before_request = fs::read(&request_path).unwrap();
    let app_lease = StoreProcessLease::acquire(&f.layout).unwrap();
    assert!(matches!(
        execute_manual_recovery(
            &f.layout,
            &request.token,
            &f.trust,
            &FixtureVerifier,
            &Restart(&f.layout)
        ),
        Err(UpdateError::Conflict)
    ));
    assert_eq!(fs::read(&journal_path).unwrap(), before_journal);
    assert_eq!(fs::read(&request_path).unwrap(), before_request);
    drop(app_lease);
    let mut parent = std::process::Command::new("/bin/sleep")
        .arg("10")
        .spawn()
        .unwrap();
    let pid = parent.id();
    struct Restart<'a>(&'a UpdateLayout);
    impl RestartAdapter for Restart<'_> {
        fn restart(&self, _: &Path, _: &AppIdentity) -> Result<()> {
            let _new_app = StoreProcessLease::acquire(self.0)?;
            Ok(())
        }
    }
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            execute_helper_transaction(
                &f.layout,
                &request.token,
                pid,
                &f.trust,
                &FixtureVerifier,
                &Restart(&f.layout),
                true,
            )
        });
        let start = std::time::Instant::now();
        while !transaction.directory().join("ready.json").exists() {
            assert!(start.elapsed() < std::time::Duration::from_secs(3));
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            fs::read_to_string(f.layout.installed_app.join("build")).unwrap(),
            "1"
        );
        assert!(!transaction.directory().join("receipt.json").exists());
        parent.kill().unwrap();
        parent.wait().unwrap();
        worker.join().unwrap().unwrap();
    });
    assert_eq!(
        fs::read_to_string(f.layout.installed_app.join("build")).unwrap(),
        "2"
    );
    f.prove_data();
}

#[test]
fn failed_active_publication_never_exposes_new_stage() {
    let f = Fixture::new(true);
    fs::create_dir(f.layout.state_root.join("active.json")).unwrap();
    let mut backend = TransactionBackend::new(f);
    assert!(backend
        .execute(&UpdateCommand::StageOffline {}, &AtomicBool::new(false))
        .is_err());
    assert!(backend.preview().is_none());
    assert!(backend
        .execute(
            &UpdateCommand::PrepareCheckpoint {
                token: uuid::Uuid::new_v4().to_string()
            },
            &AtomicBool::new(false)
        )
        .is_err());
}
#[test]
fn healthy_startup_can_retire_transaction_and_preserve_checkpoint() {
    let f = Fixture::new(true);
    let mut t = f.stage();
    f.checkpoint(&mut t);
    helper(&f, &mut t, HelperOperation::Apply, &|_| Ok(())).unwrap();
    t.acknowledge_health(
        &f.layout,
        &AppIdentity {
            bundle_id: BUNDLE_ID.into(),
            version: "0.2.0".into(),
            build: 2,
            developer_team_id: "FIXTURE123".into(),
            notarized: true,
        },
        &[
            (StoreKind::Personal, Some(2)),
            (StoreKind::History, Some(2)),
        ],
        &FixtureVerifier,
        &AtomicBool::new(false),
    )
    .unwrap();
    record_active(&f.layout, &t.journal.token).unwrap();
    let directory = t.directory();
    let marker = f.layout.state_root.join("active.json");
    let mut backend = TransactionBackend::resume(f, &t.journal.token).unwrap();
    assert_eq!(backend.preview().unwrap().phase, UpdatePhase::Healthy);
    // Same release is correctly rejected by compatibility, not trapped in recovery.
    assert!(!matches!(
        backend.execute(&UpdateCommand::StageOffline {}, &AtomicBool::new(false)),
        Err(UpdateError::RecoveryRequired)
    ));
    backend
        .execute(&UpdateCommand::Cancel {}, &AtomicBool::new(false))
        .unwrap();
    assert!(backend.preview().is_none());
    assert!(!marker.exists());
    assert!(directory.exists());
}

#[test]
fn privacy_cancel_never_interrupts_admitted_helper_handoff() {
    let controller = UpdateController::default();
    let admission = controller
        .admit(
            0,
            UpdateCommand::Apply {
                token: "synthetic".into(),
            },
        )
        .unwrap();
    assert!(controller.cancel_preparation().unwrap().is_none());
    assert!(controller.admit(1, UpdateCommand::Cancel {}).is_err());
    assert!(controller.execute(admission).is_err());
    assert!(controller.cancel_preparation().unwrap().is_some());
}
#[test]
fn unsupported_installation_still_owns_store_process_exclusion() {
    let temporary = tempfile::tempdir().unwrap();
    let root = temporary.path().join("updates");
    new_directory(&root).unwrap();
    // No installed bundle, trust, active marker or transaction is needed for
    // the development app to exclude a recovery helper before stores open.
    let lease = StoreProcessLease::acquire_root(&root).unwrap();
    assert!(StoreProcessLease::acquire_root(&root).is_err());
    drop(lease);
    assert!(StoreProcessLease::acquire_root(&root).is_ok());
}
