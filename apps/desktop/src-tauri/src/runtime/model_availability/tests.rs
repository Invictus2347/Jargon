use super::*;

/// "What works now" may not call screen text available while its sharing is
/// unapproved, and must say where to approve it.
#[test]
fn unapproved_sharing_makes_screen_text_unavailable_with_a_remedy() {
    let ready = || FeatureAvailability {
        feature: ModelFeature::SelectedTextReply,
        profile_id: None,
        profile_revision: None,
        state: FeatureState::Available,
        capture_allowed: true,
        dispatch_allowed: true,
        capture_reasons: vec![],
        dispatch_reasons: vec![],
        repair_actions: vec![],
        warnings: vec![],
    };
    for sharing in [
        contextual::TextSharing::Local,
        contextual::TextSharing::Granted,
    ] {
        let mut a = ready();
        require_context_sharing(&mut a, Some(sharing));
        assert!(a.dispatch_allowed && a.repair_actions.is_empty());
    }
    for (sharing, place) in [
        (contextual::TextSharing::Ask, "Settings"),
        (contextual::TextSharing::Provider, "Providers"),
    ] {
        let mut a = ready();
        require_context_sharing(&mut a, Some(sharing));
        assert!(!a.dispatch_allowed && a.state == FeatureState::Unavailable);
        assert!(a.repair_actions.iter().any(|r| r.contains(place)));
    }
}

fn connection() -> jargon_compose::Connection {
    jargon_compose::Connection {
        connection_profile_id: "fixture-route".into(),
        model_profile_revision: 1,
        tokenizer_revision: "fixture-budget".into(),
        approved_origin: "https://example.invalid".into(),
        credential_reference: Some("fixture-key-epoch-1".into()),
        route_consent_reference: "fixture-route-nonce-1".into(),
        context_tokens: 8192,
        output_tokens: 1024,
    }
}
fn error(code: jargon_direct_api::ErrorCode) -> jargon_direct_api::Error {
    jargon_direct_api::Error {
        code,
        request_may_have_been_received: true,
        usage_may_have_been_charged: false,
    }
}
#[test]
fn operational_faults_are_scoped_to_exact_route_and_credential() {
    let original = connection();
    let fault = ModelOperationalFault::from_error(
        &original,
        &error(jargon_direct_api::ErrorCode::QuotaExhausted),
    )
    .unwrap();
    assert!(fault.matches(&original));
    for field in 0..5 {
        let mut changed = original.clone();
        match field {
            0 => changed.connection_profile_id.push_str("-other"),
            1 => changed.model_profile_revision += 1,
            2 => changed.approved_origin.push_str("/other"),
            3 => changed.route_consent_reference.push_str("-new"),
            _ => changed.credential_reference = Some("fixture-key-epoch-2".into()),
        }
        assert!(
            !fault.matches(&changed),
            "rebound field {field} retained old fault"
        );
    }
}
#[test]
fn only_known_blocking_provider_errors_persist() {
    use jargon_direct_api::ErrorCode::*;
    for (code, expected) in [
        (Authentication, "authentication"),
        (QuotaExhausted, "quota_exhausted"),
        (UnavailableModel, "unavailable_model"),
        (ProviderUnavailable, "provider_unavailable"),
    ] {
        assert_eq!(
            ModelOperationalFault::from_error(&connection(), &error(code))
                .unwrap()
                .code,
            expected
        );
    }
    for code in [
        Cancelled,
        Timeout,
        RateLimited,
        Refused,
        MalformedResponse,
        ConnectionLost,
    ] {
        assert!(ModelOperationalFault::from_error(&connection(), &error(code)).is_none());
    }
}
#[test]
fn draft_clear_and_revision_do_not_erase_connection_fault() {
    let mut authority = Authority {
        coordinator: DictationCoordinator::new(),
        workers: 0,
        cancellation: CancellationToken::new(),
        model_cancellation: CancellationToken::new(),
        model_busy: false,
        retry: None,
        audio_deadline: None,
        mappings: None,
        mapping_options: ResolveOptions::default(),
        mapping_domain: None,
        mapping_result: None,
        code_phrase: None,
        recognition: None,
        cleanup: None,
        selection: selection::SelectionHost::default(),
        window: window_context::WindowHost::default(),
        preparation: preparation::PreparationHost::default(),
        invocation: invocation::InvocationHost::default(),
        contextual: contextual::ContextualHost::default(),
        entry: jargon_domain::session_entry::SessionEntry::default(),
        reply: reply::ReplyHost::default(),
        image: screenshot::ScreenshotHost::default(),
        ocr: ocr::OcrHost::default(),
        model_failure: ModelOperationalFault::from_error(
            &connection(),
            &error(jargon_direct_api::ErrorCode::QuotaExhausted),
        ),
        output: insertion::OutputState::default(),
        composition: composition::CompositionState::default(),
        last_transcript: None,
    };
    authority.composition.clear();
    authority.coordinator.dismiss().unwrap();
    let fault = authority
        .model_failure
        .as_ref()
        .expect("draft lifecycle erased provider state");
    assert!(fault.matches(&connection()));
    assert_eq!(fault.code, "quota_exhausted");
}

#[test]
fn observed_revocation_and_regrant_cannot_reuse_a_permission_revision() {
    let mut state = PermissionObservation::default();
    let first = state.observe(true, true, true).unwrap();
    assert_eq!(state.observe(true, true, true).unwrap(), first);
    assert!(state.observe(true, false, true).unwrap() > first);
    assert!(state.observe(true, true, true).unwrap() > first + 1);
}
