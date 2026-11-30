use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
#[derive(Default)]
struct State {
    refusal: Option<Reason>,
    captures: usize,
    writes: usize,
    value: String,
    unknown: bool,
    after_dispatch: Option<Box<dyn Fn() + Send>>,
}
struct FakeBackend {
    state: Arc<Mutex<State>>,
    selected: bool,
}
struct FakeTarget {
    state: Arc<Mutex<State>>,
    selected: bool,
    dispatched: bool,
}
struct FakeRecovery {
    state: Arc<Mutex<State>>,
    expected: String,
}
fn metadata(selected: bool) -> TargetMetadata {
    TargetMetadata {
        adapter: AdapterId::TextEditPlainText,
        version: "fixture-version".into(),
        os_build: "fixture-os".into(),
        selected,
        direct: true,
    }
}
fn qualification() -> Qualification {
    Qualification {
        adapter: AdapterId::TextEditPlainText,
        strategy: Strategy::DirectAccessibility,
        app_version: "fixture-version".into(),
        macos_build: "fixture-os".into(),
        evidence_id: "unit-model-only-not-device-admission".into(),
    }
}
impl Backend for FakeBackend {
    fn capture(&self, _qualifications: &[Qualification]) -> Result<Box<dyn Target>, Reason> {
        self.state.lock().unwrap().captures += 1;
        Ok(Box::new(FakeTarget {
            state: self.state.clone(),
            selected: self.selected,
            dispatched: false,
        }))
    }
    fn permission(&self, _request: bool) -> bool {
        true
    }
    fn copy(&self, text: &str) -> Result<(), Reason> {
        self.state.lock().unwrap().value = text.into();
        Ok(())
    }
}
impl Target for FakeTarget {
    fn metadata(&self) -> TargetMetadata {
        metadata(self.selected)
    }
    fn selection_preview(&self) -> Result<SelectionPreview, Reason> {
        Ok(SelectionPreview {
            text: "synthetic selection".into(),
            truncated: false,
            selected_utf16_length: 19,
        })
    }
    fn dispatch(
        &mut self,
        text: &str,
        _intent: InsertIntent,
        _focus: FocusIntent,
        _strategy: Strategy,
        authorize: &mut dyn FnMut() -> bool,
    ) -> NativeResult {
        if self.dispatched {
            return NativeResult::refused(Reason::AlreadyDispatched);
        }
        if let Some(reason) = self.state.lock().unwrap().refusal {
            return NativeResult::refused(reason);
        }
        if !authorize() {
            return NativeResult::refused(Reason::AuthorizationRejected);
        }
        self.dispatched = true;
        let after = self.state.lock().unwrap().after_dispatch.take();
        if let Some(after) = after {
            after();
        }
        let mut state = self.state.lock().unwrap();
        state.writes += 1;
        state.value = text.into();
        if state.unknown {
            NativeResult {
                outcome: Outcome::AttemptedUnverified,
                reason: Reason::DispatchUnconfirmed,
                restored: None,
                clipboard_recovery: None,
                recovery: None,
            }
        } else {
            NativeResult {
                outcome: Outcome::VerifiedInserted,
                reason: Reason::None,
                restored: None,
                clipboard_recovery: None,
                recovery: Some(Box::new(FakeRecovery {
                    state: self.state.clone(),
                    expected: text.into(),
                })),
            }
        }
    }
}
impl Recovery for FakeRecovery {
    fn restore(&mut self, original: &str, authorize: &mut dyn FnMut() -> bool) -> NativeResult {
        if self.state.lock().unwrap().value != self.expected {
            return NativeResult::refused(Reason::RecoveryChanged);
        }
        if !authorize() {
            return NativeResult::refused(Reason::AuthorizationRejected);
        }
        let mut state = self.state.lock().unwrap();
        state.writes += 1;
        state.value = original.into();
        NativeResult {
            outcome: Outcome::VerifiedInserted,
            reason: Reason::None,
            restored: None,
            clipboard_recovery: None,
            recovery: None,
        }
    }
}
fn broker(selected: bool, qualified: bool) -> (InsertionBroker, Arc<Mutex<State>>) {
    let state = Arc::new(Mutex::new(State::default()));
    (
        InsertionBroker::with_backend(
            Box::new(FakeBackend {
                state: state.clone(),
                selected,
            }),
            if qualified {
                vec![qualification()]
            } else {
                vec![]
            },
        ),
        state,
    )
}
fn prepare(broker: &InsertionBroker, target: &CapturedTarget) -> PreparedInsertion {
    broker
        .prepare(
            target,
            "synthetic draft",
            InsertIntent::CaretOnly,
            FocusIntent::RequireCurrentTarget,
        )
        .unwrap()
}
#[test]
fn unqualified_adapter_remains_copy_only() {
    let (broker, state) = broker(false, false);
    assert!(matches!(
        broker.capture_target(),
        Err(Reason::AdapterUnqualified)
    ));
    broker.copy_explicit("synthetic copy").unwrap();
    assert_eq!(state.lock().unwrap().captures, 0);
    assert_eq!(state.lock().unwrap().writes, 0);
}
#[test]
fn selection_replacement_requires_distinct_intent() {
    let (broker, _) = broker(true, true);
    let target = broker.capture_target().unwrap();
    assert!(matches!(
        broker.prepare(
            &target,
            "synthetic",
            InsertIntent::CaretOnly,
            FocusIntent::RequireCurrentTarget
        ),
        Err(Reason::SelectionRequiresConsent)
    ));
    assert!(broker
        .prepare(
            &target,
            "synthetic",
            InsertIntent::ReplaceSelectionExplicitly,
            FocusIntent::ReturnToRecordedTargetExplicitly
        )
        .is_ok());
}
#[test]
fn cancel_or_expired_revision_at_final_boundary_prevents_dispatch() {
    for choice in [
        AuthorizationDecision::Cancelled,
        AuthorizationDecision::Rejected,
    ] {
        let (broker, state) = broker(false, true);
        let target = broker.capture_target().unwrap();
        let receipt = broker.dispatch_once(prepare(&broker, &target), || choice);
        assert_eq!(receipt.outcome, Outcome::NotInserted);
        assert_eq!(state.lock().unwrap().writes, 0);
        assert_eq!(
            receipt.reason,
            if choice == AuthorizationDecision::Cancelled {
                Reason::CancelledBeforeDispatch
            } else {
                Reason::AuthorizationRejected
            }
        );
    }
}
#[test]
fn purge_before_dispatch_invalidates_old_target_and_prepared_text() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let prepared = prepare(&broker, &target);
    broker.purge();
    let receipt = broker.dispatch_once(prepared, || {
        panic!("old proof must never ask for authority")
    });
    assert_eq!(receipt.reason, Reason::CancelledBeforeDispatch);
    assert_eq!(state.lock().unwrap().writes, 0);
    assert!(matches!(
        broker.prepare(
            &target,
            "synthetic",
            InsertIntent::CaretOnly,
            FocusIntent::RequireCurrentTarget
        ),
        Err(Reason::CancelledBeforeDispatch)
    ));
}
#[test]
fn cancellation_during_authorization_still_prevents_output() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        broker.purge();
        AuthorizationDecision::Authorized
    });
    assert_eq!(receipt.reason, Reason::CancelledBeforeDispatch);
    assert_eq!(state.lock().unwrap().writes, 0);
}
#[test]
fn native_refusals_do_not_consume_authority_or_write() {
    for reason in [
        Reason::TargetChanged,
        Reason::ProcessExited,
        Reason::SecureField,
        Reason::ReadOnly,
        Reason::ProofIncomplete,
        Reason::ClipboardUnsupported,
        Reason::ClipboardChanged,
    ] {
        let (broker, state) = broker(false, true);
        let target = broker.capture_target().unwrap();
        state.lock().unwrap().refusal = Some(reason);
        let receipt = broker.dispatch_once(prepare(&broker, &target), || {
            panic!("refusal must happen before authority")
        });
        assert_eq!(receipt.outcome, Outcome::NotInserted);
        assert_eq!(receipt.reason, reason);
        assert_eq!(state.lock().unwrap().writes, 0);
    }
}
#[test]
fn duplicate_prepared_objects_cannot_repeat_native_dispatch() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let first = prepare(&broker, &target);
    let second = prepare(&broker, &target);
    assert_eq!(
        broker
            .dispatch_once(first, || AuthorizationDecision::Authorized)
            .outcome,
        Outcome::VerifiedInserted
    );
    assert_eq!(
        broker
            .dispatch_once(second, || panic!("duplicate dispatch must not authorize"))
            .reason,
        Reason::AlreadyDispatched
    );
    assert_eq!(state.lock().unwrap().writes, 1);
}
#[test]
fn unknown_is_never_automatically_replayed_or_granted_recovery() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    state.lock().unwrap().unknown = true;
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    assert_eq!(receipt.outcome, Outcome::AttemptedUnverified);
    assert!(!receipt.original_recovery_available);
    assert_eq!(state.lock().unwrap().writes, 1);
    let confirmed = broker.confirm_inserted(&receipt.operation_id).unwrap();
    assert_eq!(confirmed.verification, Verification::UserConfirmation);
    assert!(!confirmed.original_recovery_available);
    assert_eq!(
        broker
            .restore_original_once(&receipt.operation_id, "synthetic Original", || panic!(
                "unverified restoration forbidden"
            ))
            .reason,
        Reason::RecoveryUnavailable
    );
}
#[test]
fn guarded_original_restoration_is_one_shot_and_preserves_intervening_edits() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    let restored =
        broker.restore_original_once(&receipt.operation_id, "synthetic Original", || {
            AuthorizationDecision::Authorized
        });
    assert_eq!(restored.outcome, Outcome::VerifiedInserted);
    assert_eq!(state.lock().unwrap().value, "synthetic Original");
    assert_eq!(
        broker
            .restore_original_once(&receipt.operation_id, "again", || panic!(
                "must be one-shot"
            ))
            .reason,
        Reason::RecoveryUnavailable
    );
    let target = broker.capture_target().unwrap();
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    state.lock().unwrap().value = "synthetic user's newer edit".into();
    assert_eq!(
        broker
            .restore_original_once(&receipt.operation_id, "synthetic Original", || panic!(
                "changed range must refuse"
            ))
            .reason,
        Reason::RecoveryChanged
    );
    assert_eq!(state.lock().unwrap().value, "synthetic user's newer edit");
}
#[test]
fn cancel_after_dispatch_does_not_claim_retraction_or_restore_recovery() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let copy = broker.clone();
    state.lock().unwrap().after_dispatch = Some(Box::new(move || copy.purge()));
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    assert_eq!(receipt.outcome, Outcome::VerifiedInserted);
    assert_eq!(state.lock().unwrap().writes, 1);
    assert!(!receipt.original_recovery_available);
    assert_eq!(
        broker.confirm_inserted(&receipt.operation_id).unwrap_err(),
        Reason::Expired
    );
}
#[test]
fn proof_cannot_cross_broker_authority() {
    let (one, state) = broker(false, true);
    let (two, _) = broker(false, true);
    let target = one.capture_target().unwrap();
    let prepared = prepare(&one, &target);
    assert_eq!(
        two.dispatch_once(prepared, || panic!("foreign proof forbidden"))
            .reason,
        Reason::AuthorizationRejected
    );
    assert_eq!(state.lock().unwrap().writes, 0);
}
#[test]
fn exact_version_and_os_evidence_are_required() {
    let state = Arc::new(Mutex::new(State::default()));
    let mut record = qualification();
    record.app_version = "other version".into();
    let broker = InsertionBroker::with_backend(
        Box::new(FakeBackend {
            state,
            selected: false,
        }),
        vec![record],
    );
    let target = broker.capture_target().unwrap();
    assert!(!target.summary().qualified);
    assert!(matches!(
        broker.selection_preview(&target),
        Err(Reason::AdapterUnqualified)
    ));
}
#[test]
fn authorization_is_called_once_and_hash_binds_exact_text() {
    let (broker, _) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let prepared = prepare(&broker, &target);
    let count = AtomicUsize::new(0);
    assert_eq!(
        prepared.text_hash(),
        <[u8; 32]>::from(Sha256::digest(b"synthetic draft"))
    );
    assert_eq!(prepared.target_fingerprint(), target.fingerprint());
    broker.dispatch_once(prepared, || {
        count.fetch_add(1, Ordering::SeqCst);
        AuthorizationDecision::Authorized
    });
    assert_eq!(count.load(Ordering::SeqCst), 1);
}
#[test]
fn text_limits_are_shared_by_copy_and_insert() {
    let (broker, _) = broker(false, true);
    let target = broker.capture_target().unwrap();
    for text in [
        String::new(),
        "synthetic\0text".into(),
        "x".repeat(MAX_TEXT_BYTES + 1),
    ] {
        assert!(matches!(
            broker.prepare(
                &target,
                &text,
                InsertIntent::CaretOnly,
                FocusIntent::RequireCurrentTarget
            ),
            Err(Reason::TextUnsupported)
        ));
        assert_eq!(
            broker.copy_explicit(&text).unwrap_err(),
            Reason::TextUnsupported
        );
    }
}

#[test]
fn purge_inside_original_authorization_prevents_recovery_write() {
    let (broker, state) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    let restored =
        broker.restore_original_once(&receipt.operation_id, "synthetic Original", || {
            broker.purge();
            AuthorizationDecision::Authorized
        });
    assert_eq!(restored.reason, Reason::CancelledBeforeDispatch);
    assert_eq!(state.lock().unwrap().writes, 1);
    assert!(broker.inner.recoveries.lock().unwrap().is_empty());
}
struct FakeClipboard {
    changed: bool,
    calls: Arc<AtomicUsize>,
}
impl ClipboardRecovery for FakeClipboard {
    fn restore(&mut self, authorize: &mut dyn FnMut() -> bool) -> Result<(), Reason> {
        if !authorize() {
            return Err(Reason::CancelledBeforeDispatch);
        }
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.changed {
            Err(Reason::ClipboardChanged)
        } else {
            Ok(())
        }
    }
}
fn deferred(broker: &InsertionBroker, changed: bool) -> (InsertionReceipt, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let receipt = broker.finish(
        uuid::Uuid::new_v4().to_string(),
        AdapterId::TextEditPlainText,
        Strategy::ClipboardPaste,
        broker.inner.epoch.load(Ordering::Acquire),
        NativeResult {
            outcome: Outcome::AttemptedUnverified,
            reason: Reason::DispatchUnconfirmed,
            restored: Some(false),
            clipboard_recovery: Some(Box::new(FakeClipboard {
                changed,
                calls: calls.clone(),
            })),
            recovery: None,
        },
    );
    (receipt, calls)
}
#[test]
fn deferred_clipboard_restore_is_explicit_one_shot_and_preserves_newer_copy() {
    for changed in [false, true] {
        let (broker, _) = broker(false, true);
        let (receipt, calls) = deferred(&broker, changed);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(receipt.clipboard_recovery_available);
        let restored = broker
            .restore_clipboard_once(&receipt.operation_id)
            .unwrap();
        assert_eq!(restored.clipboard_restored, Some(!changed));
        assert!(!restored.clipboard_recovery_available);
        assert_eq!(restored.outcome, Outcome::AttemptedUnverified);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            broker
                .restore_clipboard_once(&receipt.operation_id)
                .unwrap_err(),
            Reason::RecoveryUnavailable
        );
    }
}
#[test]
fn deferred_clipboard_blocks_another_paste_until_explicit_recovery() {
    let state = Arc::new(Mutex::new(State::default()));
    let mut record = qualification();
    record.strategy = Strategy::ClipboardPaste;
    let broker = InsertionBroker::with_backend(
        Box::new(FakeBackend {
            state: state.clone(),
            selected: false,
        }),
        vec![record],
    );
    let (receipt, _) = deferred(&broker, false);
    let target = broker.capture_target().unwrap();
    assert_eq!(
        broker
            .dispatch_once(prepare(&broker, &target), || panic!(
                "pending clipboard lease must block"
            ))
            .reason,
        Reason::Busy
    );
    broker
        .restore_clipboard_once(&receipt.operation_id)
        .unwrap();
    assert_eq!(
        broker
            .dispatch_once(prepare(&broker, &target), || {
                AuthorizationDecision::Authorized
            })
            .outcome,
        Outcome::VerifiedInserted
    );
}
#[test]
fn purge_and_expiry_remove_clipboard_authority_without_restore() {
    let (broker, _) = broker(false, true);
    let (receipt, calls) = deferred(&broker, false);
    broker.purge();
    assert_eq!(
        broker
            .restore_clipboard_once(&receipt.operation_id)
            .unwrap_err(),
        Reason::RecoveryUnavailable
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let (receipt, calls) = deferred(&broker, false);
    broker
        .inner
        .clipboards
        .lock()
        .unwrap()
        .get_mut(&receipt.operation_id)
        .unwrap()
        .0 = Instant::now() - MAX_AGE - Duration::from_secs(1);
    assert_eq!(
        broker
            .restore_clipboard_once(&receipt.operation_id)
            .unwrap_err(),
        Reason::Expired
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
#[test]
fn recovery_storage_expires_independently_and_has_hard_bound() {
    let (broker, _) = broker(false, true);
    let target = broker.capture_target().unwrap();
    let receipt = broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    broker
        .inner
        .recoveries
        .lock()
        .unwrap()
        .get_mut(&receipt.operation_id)
        .unwrap()
        .created = Instant::now() - MAX_AGE - Duration::from_secs(1);
    let target = broker.capture_target().unwrap();
    broker.dispatch_once(prepare(&broker, &target), || {
        AuthorizationDecision::Authorized
    });
    assert!(!broker
        .inner
        .recoveries
        .lock()
        .unwrap()
        .contains_key(&receipt.operation_id));
    for _ in 0..70 {
        let target = broker.capture_target().unwrap();
        broker.dispatch_once(prepare(&broker, &target), || {
            AuthorizationDecision::Authorized
        });
    }
    assert_eq!(broker.inner.recoveries.lock().unwrap().len(), 64);
    assert_eq!(broker.inner.receipts.lock().unwrap().len(), 64);
}
#[test]
fn old_epoch_finish_never_registers_recovery_clipboard_or_receipt() {
    let (broker, state) = broker(false, true);
    let epoch = broker.inner.epoch.load(Ordering::Acquire);
    broker.purge();
    let calls = Arc::new(AtomicUsize::new(0));
    let receipt = broker.finish(
        "old-epoch".into(),
        AdapterId::TextEditPlainText,
        Strategy::ClipboardPaste,
        epoch,
        NativeResult {
            outcome: Outcome::VerifiedInserted,
            reason: Reason::None,
            restored: Some(false),
            clipboard_recovery: Some(Box::new(FakeClipboard {
                changed: false,
                calls,
            })),
            recovery: Some(Box::new(FakeRecovery {
                state,
                expected: "synthetic".into(),
            })),
        },
    );
    assert!(!receipt.original_recovery_available);
    assert!(!receipt.clipboard_recovery_available);
    assert!(broker.inner.clipboards.lock().unwrap().is_empty());
    assert!(broker.inner.recoveries.lock().unwrap().is_empty());
    assert!(broker.inner.receipts.lock().unwrap().is_empty());
}

#[test]
fn purge_at_explicit_clipboard_restore_boundary_prevents_write() {
    struct PurgingClipboard {
        broker: InsertionBroker,
        calls: Arc<AtomicUsize>,
    }
    impl ClipboardRecovery for PurgingClipboard {
        fn restore(&mut self, authorize: &mut dyn FnMut() -> bool) -> Result<(), Reason> {
            self.broker.purge();
            if !authorize() {
                return Err(Reason::CancelledBeforeDispatch);
            }
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    let (broker, _) = broker(false, true);
    let (receipt, _) = deferred(&broker, false);
    let calls = Arc::new(AtomicUsize::new(0));
    broker
        .inner
        .clipboards
        .lock()
        .unwrap()
        .get_mut(&receipt.operation_id)
        .unwrap()
        .2 = Box::new(PurgingClipboard {
        broker: broker.clone(),
        calls: calls.clone(),
    });
    assert_eq!(
        broker
            .restore_clipboard_once(&receipt.operation_id)
            .unwrap_err(),
        Reason::CancelledBeforeDispatch
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn lease_keeps_origin_epoch_while_purge_registry_clear_is_pending() {
    let (broker, _) = broker(false, true);
    let (receipt, calls) = deferred(&broker, false);
    // Model purge's first linearization step before it can acquire/clear the lease registry.
    broker.inner.epoch.fetch_add(1, Ordering::AcqRel);
    assert_eq!(
        broker
            .restore_clipboard_once(&receipt.operation_id)
            .unwrap_err(),
        Reason::CancelledBeforeDispatch
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    broker.purge();
}

#[test]
fn host_rejection_or_privacy_purge_inside_clipboard_guard_prevents_write() {
    for purge in [false, true] {
        let (broker, _) = broker(false, true);
        let (receipt, calls) = deferred(&broker, false);
        let checks = AtomicUsize::new(0);
        let result = broker.restore_clipboard_authorized(&receipt.operation_id, || {
            checks.fetch_add(1, Ordering::SeqCst);
            if purge {
                broker.purge();
                AuthorizationDecision::Authorized
            } else {
                AuthorizationDecision::Rejected
            }
        });
        assert_eq!(result.unwrap_err(), Reason::CancelledBeforeDispatch);
        assert_eq!(checks.load(Ordering::SeqCst), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(broker
            .restore_clipboard_once(&receipt.operation_id)
            .is_err());
    }
}

// ---- Generic dictation delivery (auto.rs) ----
mod auto_delivery {
    use super::*;

    fn app(executable: bool) -> AppFocus {
        AppFocus {
            pid: 42,
            birth_seconds: 1,
            birth_micros: 2,
            executable,
        }
    }
    /// The target read the pasteboard and the earlier clipboard is back.
    const READ: Result<PasteReport, Reason> = Ok(PasteReport {
        receipt: Receipt::Read,
        clipboard: ClipboardAfter::Restored,
    });
    fn ok_probe() -> FocusProbe {
        FocusProbe {
            trusted: true,
            front_matches: true,
            secure_input: false,
            secure_field: false,
            field: FieldProbe::Unknown,
        }
    }

    #[test]
    fn any_focused_app_gets_paste_without_an_admission_list() {
        // The broker has zero qualifications; generic delivery must not depend on them.
        assert_eq!(
            auto::decide(Some(&app(false)), &ok_probe(), "hello world"),
            AutoDecision::Paste
        );
    }

    #[test]
    fn secure_field_or_secure_input_never_pastes_even_if_everything_else_is_fine() {
        let field = FocusProbe {
            secure_field: true,
            ..ok_probe()
        };
        let input = FocusProbe {
            secure_input: true,
            ..ok_probe()
        };
        for probe in [field, input] {
            assert_eq!(
                auto::decide(Some(&app(false)), &probe, "hunter2"),
                AutoDecision::Copy(Reason::SecureField)
            );
        }
        // Secure refusal wins over a focus change, so the message names the real risk.
        let both = FocusProbe {
            secure_field: true,
            front_matches: false,
            ..ok_probe()
        };
        assert_eq!(
            auto::decide(Some(&app(false)), &both, "x"),
            AutoDecision::Copy(Reason::SecureField)
        );
    }

    #[test]
    fn focus_moving_to_another_app_mid_recording_falls_back_to_copy() {
        let moved = FocusProbe {
            front_matches: false,
            ..ok_probe()
        };
        assert_eq!(
            auto::decide(Some(&app(false)), &moved, "text"),
            AutoDecision::Copy(Reason::TargetChanged)
        );
    }

    #[test]
    fn missing_accessibility_copies_instead_of_silently_dropping_text() {
        let untrusted = FocusProbe {
            trusted: false,
            ..ok_probe()
        };
        assert_eq!(
            auto::decide(Some(&app(false)), &untrusted, "text"),
            AutoDecision::Copy(Reason::PermissionRequired)
        );
    }

    #[test]
    fn terminals_accept_single_line_but_never_multiline_that_could_execute() {
        assert_eq!(
            auto::decide(Some(&app(true)), &ok_probe(), "git status please"),
            AutoDecision::Paste
        );
        assert_eq!(
            auto::decide(Some(&app(true)), &ok_probe(), "ls\nrm -rf x"),
            AutoDecision::Copy(Reason::ExecutableTarget)
        );
    }

    #[test]
    fn no_recorded_app_or_blank_text_keeps_the_draft_for_review() {
        assert_eq!(auto::decide(None, &ok_probe(), "text"), AutoDecision::Keep);
        assert_eq!(
            auto::decide(Some(&app(false)), &ok_probe(), "  \n"),
            AutoDecision::Keep
        );
    }

    #[derive(Default)]
    struct Calls {
        pasted: Vec<String>,
        copied: Vec<String>,
    }
    struct AutoBackend {
        probe: FocusProbe,
        paste_result: Result<PasteReport, Reason>,
        copy_fails: bool,
        calls: Arc<Mutex<Calls>>,
    }
    impl Backend for AutoBackend {
        fn capture(&self, _q: &[Qualification]) -> Result<Box<dyn Target>, Reason> {
            Err(Reason::AdapterUnqualified)
        }
        fn permission(&self, _request: bool) -> bool {
            self.probe.trusted
        }
        fn copy(&self, text: &str) -> Result<(), Reason> {
            if self.copy_fails {
                return Err(Reason::NativeUnavailable);
            }
            self.calls.lock().unwrap().copied.push(text.into());
            Ok(())
        }
        fn front_app(&self) -> Option<AppFocus> {
            Some(app(false))
        }
        fn probe(&self, _focus: &AppFocus) -> FocusProbe {
            self.probe
        }
        fn paste(&self, text: &str, _focus: &AppFocus) -> Result<PasteReport, Reason> {
            self.calls.lock().unwrap().pasted.push(text.into());
            self.paste_result
        }
    }
    fn broker(
        probe: FocusProbe,
        paste_result: Result<PasteReport, Reason>,
        copy_fails: bool,
    ) -> (InsertionBroker, Arc<Mutex<Calls>>) {
        let calls = Arc::new(Mutex::new(Calls::default()));
        let backend = AutoBackend {
            probe,
            paste_result,
            copy_fails,
            calls: calls.clone(),
        };
        (
            InsertionBroker::with_backend(Box::new(backend), Vec::new()),
            calls,
        )
    }

    #[test]
    fn successful_paste_never_touches_copy_and_reports_clipboard_restore() {
        let (broker, calls) = broker(ok_probe(), READ, false);
        let outcome = broker.deliver(Some(&app(false)), "draft text");
        assert_eq!(
            outcome,
            AutoOutcome::Pasted {
                clipboard_restored: true
            }
        );
        assert_eq!(outcome.notice(), None, "success is silent, like Handy");
        let calls = calls.lock().unwrap();
        assert_eq!(calls.pasted, vec!["draft text".to_string()]);
        assert!(calls.copied.is_empty());
    }

    /// Command delivery pastes into a text field in the app focused at the shortcut,
    /// restoring the clipboard, exactly like dictation.
    #[test]
    fn command_result_pastes_into_the_focused_field_and_restores_the_clipboard() {
        for field in [FieldProbe::Editable, FieldProbe::Unknown] {
            let probe = FocusProbe {
                field,
                ..ok_probe()
            };
            let (broker, calls) = broker(probe, READ, false);
            assert_eq!(
                broker.deliver_into_field(Some(&app(false)), "Thanks, Thursday works."),
                AutoOutcome::Pasted {
                    clipboard_restored: true
                }
            );
            let calls = calls.lock().unwrap();
            assert_eq!(calls.pasted, vec!["Thanks, Thursday works.".to_string()]);
            assert!(calls.copied.is_empty());
        }
    }

    /// Focus moved to another app before the result arrived: never paste there.
    #[test]
    fn command_result_after_a_focus_change_goes_to_the_clipboard_with_a_notice() {
        let moved = FocusProbe {
            front_matches: false,
            field: FieldProbe::Editable,
            ..ok_probe()
        };
        let (broker, calls) = broker(moved, READ, false);
        let outcome = broker.deliver_into_field(Some(&app(false)), "reply");
        assert_eq!(outcome, AutoOutcome::Copied(Reason::TargetChanged));
        assert!(outcome.notice().unwrap().contains("clipboard"));
        let calls = calls.lock().unwrap();
        assert!(calls.pasted.is_empty());
        assert_eq!(calls.copied, vec!["reply".to_string()]);
    }

    /// No editable field at the cursor: the clipboard gets the text and says why.
    /// Plain dictation keeps its existing behaviour for the same probe.
    #[test]
    fn command_result_without_an_editable_field_is_copied_not_pasted() {
        let button = FocusProbe {
            field: FieldProbe::NotEditable,
            ..ok_probe()
        };
        assert_eq!(
            auto::decide_into_field(Some(&app(false)), &button, "text"),
            AutoDecision::Copy(Reason::ReadOnly)
        );
        assert_eq!(
            auto::decide(Some(&app(false)), &button, "text"),
            AutoDecision::Paste
        );
        // Secure refusal still wins over the field check.
        let secure = FocusProbe {
            secure_input: true,
            ..button
        };
        assert_eq!(
            auto::decide_into_field(Some(&app(false)), &secure, "text"),
            AutoDecision::Copy(Reason::SecureField)
        );
        let (broker, calls) = broker(button, READ, false);
        let outcome = broker.deliver_into_field(Some(&app(false)), "summary");
        assert_eq!(outcome, AutoOutcome::Copied(Reason::ReadOnly));
        assert!(outcome.notice().unwrap().contains("No text field"));
        assert!(calls.lock().unwrap().pasted.is_empty());
    }

    /// Regression: a chord that was posted but never read used to be
    /// reported as Inserted while the clipboard was put back, losing the words.
    #[test]
    fn a_paste_nobody_read_is_never_called_inserted_and_keeps_the_words_on_the_clipboard() {
        // No receipt means the clipboard must still hold the transcript, not be restored.
        assert_eq!(
            auto::settle(true, Receipt::Missing, true),
            auto::Settle::KeepTranscript
        );
        let unread = PasteReport {
            receipt: Receipt::Missing,
            clipboard: ClipboardAfter::Transcript,
        };
        let (broker, calls) = broker(ok_probe(), Ok(unread), false);
        let outcome = broker.deliver(Some(&app(false)), "draft text");
        assert_eq!(outcome, AutoOutcome::Unconfirmed);
        assert!(outcome.notice().unwrap().contains('\u{2318}'));
        // The chord may still land late; a second copy or paste would double the text.
        let calls = calls.lock().unwrap();
        assert_eq!(calls.pasted.len(), 1);
        assert!(calls.copied.is_empty());
    }

    #[test]
    fn a_read_receipt_is_what_makes_a_paste_inserted_and_frees_the_clipboard() {
        assert_eq!(
            auto::settle(true, Receipt::Read, true),
            auto::Settle::Restore
        );
        assert_eq!(
            READ.unwrap().outcome(),
            AutoOutcome::Pasted {
                clipboard_restored: true
            }
        );
        // A clipboard manager took the one receipt before the chord: nothing can be
        // observed, so this behaves like the paste did before receipts existed.
        assert_eq!(
            auto::settle(true, Receipt::Unknowable, true),
            auto::Settle::Restore
        );
        // Nothing was posted (focus moved, secure field): the earlier clipboard returns
        // and the caller's explicit copy fallback takes over.
        assert_eq!(
            auto::settle(false, Receipt::Missing, true),
            auto::Settle::Restore
        );
    }

    /// Whatever happened to the paste, a clipboard the user changed meanwhile is theirs.
    #[test]
    fn a_clipboard_the_user_changed_is_never_overwritten() {
        for posted in [false, true] {
            for receipt in [Receipt::Missing, Receipt::Read, Receipt::Unknowable] {
                assert_eq!(
                    auto::settle(posted, receipt, false),
                    auto::Settle::Leave,
                    "posted={posted} {receipt:?}"
                );
            }
        }
        // Read, but the user's copy is on the clipboard: inserted, and not "restored".
        let read = PasteReport {
            receipt: Receipt::Read,
            clipboard: ClipboardAfter::NewerCopy,
        };
        assert_eq!(
            read.outcome(),
            AutoOutcome::Pasted {
                clipboard_restored: false
            }
        );
        // Unread and the clipboard is the user's: the words are in neither place, so
        // the draft stays in Jargon instead of a "Copied" that would be untrue.
        let lost = PasteReport {
            receipt: Receipt::Missing,
            clipboard: ClipboardAfter::NewerCopy,
        };
        assert_eq!(
            lost.outcome(),
            AutoOutcome::Kept(Some(Reason::ClipboardChanged))
        );
    }

    /// Option+Space and Option+Command shortcuts leave a modifier down for a moment;
    /// pasting through it would send Option+Cmd+V.
    #[test]
    fn paste_waits_for_the_shortcut_modifiers_to_be_released_but_never_forever() {
        use std::time::Duration;
        const OPTION: u8 = 2;
        // Nothing held: no delay at all.
        let mut slept = Duration::ZERO;
        assert_eq!(auto::wait_for_modifier_release(|| 0, |d| slept += d), 0);
        assert_eq!(slept, Duration::ZERO);
        // Released after 80 ms: the wait ends then, not at the deadline.
        let clock = std::cell::Cell::new(Duration::ZERO);
        let held = || {
            if clock.get() < Duration::from_millis(80) {
                OPTION
            } else {
                0
            }
        };
        assert_eq!(
            auto::wait_for_modifier_release(held, |d| clock.set(clock.get() + d)),
            0
        );
        assert_eq!(clock.get(), Duration::from_millis(80));
        // Never released: gives up at the bound and reports what is still down, so the
        // chord can release it instead of the dictation hanging.
        let mut slept = Duration::ZERO;
        assert_eq!(
            auto::wait_for_modifier_release(|| OPTION, |d| slept += d),
            OPTION
        );
        assert_eq!(slept, auto::MODIFIER_WAIT);
    }

    #[test]
    fn secure_field_refusal_copies_and_never_reaches_native_paste() {
        let probe = FocusProbe {
            secure_field: true,
            ..ok_probe()
        };
        let (broker, calls) = broker(probe, READ, false);
        let outcome = broker.deliver(Some(&app(false)), "secret words");
        assert_eq!(outcome, AutoOutcome::Copied(Reason::SecureField));
        assert!(outcome.notice().unwrap().contains("copied"));
        let calls = calls.lock().unwrap();
        assert!(
            calls.pasted.is_empty(),
            "no keystroke may reach a secure field"
        );
        assert_eq!(calls.copied, vec!["secret words".to_string()]);
    }

    #[test]
    fn native_paste_failure_falls_back_to_copy_with_the_native_reason() {
        // E.g. focus changed in the 50 ms between probe and Cmd+V.
        let (broker, calls) = broker(ok_probe(), Err(Reason::TargetChanged), false);
        assert_eq!(
            broker.deliver(Some(&app(false)), "late"),
            AutoOutcome::Copied(Reason::TargetChanged)
        );
        assert_eq!(calls.lock().unwrap().copied, vec!["late".to_string()]);
    }

    #[test]
    fn copy_failure_keeps_the_draft_for_review_and_says_so() {
        let moved = FocusProbe {
            front_matches: false,
            ..ok_probe()
        };
        let (broker, _) = broker(moved, READ, true);
        let outcome = broker.deliver(Some(&app(false)), "text");
        assert_eq!(outcome, AutoOutcome::Kept(Some(Reason::TargetChanged)));
        assert!(outcome.notice().is_some());
    }

    #[test]
    fn session_started_inside_jargon_is_left_for_in_app_review() {
        let (broker, calls) = broker(ok_probe(), READ, false);
        assert_eq!(broker.deliver(None, "text"), AutoOutcome::Kept(None));
        let calls = calls.lock().unwrap();
        assert!(calls.pasted.is_empty() && calls.copied.is_empty());
    }
}
