use super::*;
fn begin(c: &mut Coordinator) -> SessionKey {
    c.dispatch(PracticeCommandV1::Begin {
        practice_consent: true,
    })
    .unwrap()
    .snapshot
    .session
    .unwrap()
}
fn stop(c: &mut Coordinator, session: SessionKey) -> CompletionTicket {
    c.dispatch(PracticeCommandV1::Stop { session })
        .unwrap()
        .pending
        .unwrap()
}
#[test]
fn native_original_is_immutable_and_completion_once() {
    let mut c = Coordinator::new();
    let key = begin(&mut c);
    let ticket = stop(&mut c, key.clone());
    assert_eq!(c.snapshot().phase, PracticePhase::Processing);
    c.complete(ticket.clone()).unwrap();
    let ready = c.snapshot();
    assert_eq!(ready.original.as_ref().unwrap().text, PRACTICE_ORIGINAL);
    assert!(c.complete(ticket).is_none());
    assert!(c
        .dispatch(PracticeCommandV1::Stop { session: key })
        .is_err());
    assert_eq!(c.snapshot(), ready);
}
#[test]
fn cancel_and_supersession_reject_delayed_completion() {
    let mut c = Coordinator::new();
    let old = begin(&mut c);
    let ticket = stop(&mut c, old.clone());
    c.dispatch(PracticeCommandV1::Cancel {
        session: old.clone(),
    })
    .unwrap();
    assert!(c.complete(ticket.clone()).is_none());
    assert!(c.snapshot().original.is_none());
    let newer = begin(&mut c);
    assert!(newer.generation > old.generation);
    let unchanged = c.snapshot();
    assert!(c.complete(ticket).is_none());
    assert_eq!(
        c.dispatch(PracticeCommandV1::Cancel { session: old })
            .err()
            .unwrap()
            .code,
        ErrorCode::StaleSession
    );
    assert_eq!(c.snapshot(), unchanged);
}
#[test]
fn duplicate_begin_and_consent_are_enforced() {
    let mut c = Coordinator::new();
    assert_eq!(
        c.dispatch(PracticeCommandV1::Begin {
            practice_consent: false
        })
        .err()
        .unwrap()
        .code,
        ErrorCode::ConsentRequired
    );
    begin(&mut c);
    let unchanged = c.snapshot();
    assert_eq!(
        c.dispatch(PracticeCommandV1::Begin {
            practice_consent: true
        })
        .err()
        .unwrap()
        .code,
        ErrorCode::SessionActive
    );
    assert_eq!(c.snapshot(), unchanged);
}
#[test]
fn cancel_during_capture_is_idempotently_rejected_on_repeat() {
    let mut c = Coordinator::new();
    let key = begin(&mut c);
    c.dispatch(PracticeCommandV1::Cancel {
        session: key.clone(),
    })
    .unwrap();
    let cancelled = c.snapshot();
    assert!(c
        .dispatch(PracticeCommandV1::Cancel {
            session: key.clone()
        })
        .is_err());
    assert!(c
        .dispatch(PracticeCommandV1::Stop { session: key })
        .is_err());
    assert_eq!(c.snapshot(), cancelled);
    assert!(cancelled.original.is_none());
}
#[test]
fn strict_ipc_fixture_failures_have_no_mutations_or_payload_leak() {
    let mut c = Coordinator::new();
    let fixtures: serde_json::Value =
        serde_json::from_str(include_str!("../../contracts/fixtures/invalid.json")).unwrap();
    for fixture in fixtures.as_array().unwrap() {
        let before = c.snapshot();
        let error = c
            .dispatch_json(fixture["payload"].as_str().unwrap())
            .err()
            .unwrap_or_else(|| panic!("accepted invalid fixture {}", fixture["id"]));
        assert_eq!(error.code, ErrorCode::MalformedCommand, "{}", fixture["id"]);
        assert_eq!(c.snapshot(), before);
        assert!(!error.message.contains("PRIVATE_SENTINEL"));
    }
    assert_eq!(
        c.dispatch_json(&"x".repeat(MAX_ENVELOPE_BYTES + 1))
            .err()
            .unwrap()
            .code,
        ErrorCode::OversizedCommand
    );
}
#[test]
fn snapshot_reload_rehydrates_without_restarting() {
    let mut c = Coordinator::new();
    let key = begin(&mut c);
    let before = c.snapshot();
    for _ in 0..3 {
        assert_eq!(
            c.dispatch(PracticeCommandV1::GetSessionSnapshot {})
                .unwrap()
                .snapshot,
            before
        );
    }
    let ticket = stop(&mut c, key);
    c.complete(ticket);
    let ready = c.snapshot();
    assert_eq!(
        c.dispatch(PracticeCommandV1::GetSessionSnapshot {})
            .unwrap()
            .snapshot,
        ready
    );
}
#[test]
fn lifecycle_has_authority_order_and_monotonic_time() {
    let mut c = Coordinator::new();
    let first = c
        .dispatch(PracticeCommandV1::Begin {
            practice_consent: true,
        })
        .unwrap()
        .event
        .unwrap();
    let second = c
        .dispatch(PracticeCommandV1::Stop {
            session: first.snapshot.session.clone().unwrap(),
        })
        .unwrap();
    let last = c.complete(second.pending.unwrap()).unwrap();
    assert_eq!(last.event_sequence, 3);
    assert_eq!(last.revision_id, Some(1));
    assert_eq!(last.generation, 1);
    assert_eq!(last.session_id, first.session_id);
    assert!(last.monotonic_time_ms >= first.monotonic_time_ms);
    assert_eq!(last.event_sequence, last.snapshot.event_sequence);
}
#[test]
fn dismissal_lock_sleep_and_expiry_invalidate_work() {
    for kind in [EventKind::Dismissed, EventKind::PrivacyPurged] {
        let mut c = Coordinator::new();
        let key = begin(&mut c);
        let ticket = stop(&mut c, key);
        c.purge(kind);
        assert!(c.complete(ticket).is_none());
        assert!(c.snapshot().session.is_none());
    }
    let mut c = Coordinator::new();
    let key = begin(&mut c);
    let ticket = stop(&mut c, key);
    c.complete(ticket);
    assert!(c.expire_at(RECOVERY_TTL_MS - 1.0).is_none());
    assert!(c.expire_at(RECOVERY_TTL_MS + 1000.0).is_some());
    assert!(c.snapshot().original.is_none());
}
