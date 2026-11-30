use super::*;
fn key(generation: u32, revision_id: u32) -> DictationKey {
    DictationKey {
        session_id: "fixture".into(),
        generation,
        revision_id,
    }
}
#[test]
fn override_is_session_bound_survives_review_revision_and_never_mutates_preferences() {
    let prefs = Preferences::default();
    let mut host = ContextualHost {
        session: Some(key(1, 1)),
        source: Some(ContextualSource::ReadableText),
        insert: false,
        image_only: false,
    };
    let effective = host.preferences(&key(1, 2), &prefs);
    assert_eq!(effective.mode, Mode::Jargon);
    assert!(effective.context_enabled);
    assert_eq!(prefs.mode, Mode::Dictate);
    assert!(!prefs.context_enabled);
    assert_eq!(host.preferences(&key(2, 1), &prefs), prefs);
    host.clear();
    assert_eq!(host.preferences(&key(1, 2), &prefs), prefs);
}
/// Screen text never leaves the device on a route the user has not approved,
/// and approving one rewriter never approves another.
#[test]
fn screen_text_needs_consent_for_the_exact_route_before_egress() {
    let connection = |route: &str, model: &str| SelectionConnection {
        profile_id: "profile".into(),
        model_revision: 1,
        origin: "https://example.invalid".into(),
        model: model.into(),
        route: route.into(),
        consent_revision: 1,
        connection_nonce: "nonce".into(),
        settings_revision: 1,
    };
    for local in ["bundled_local", "loopback"] {
        assert_eq!(text_sharing(local, false, "k", None), TextSharing::Local);
    }
    for api in ["direct_api", "openrouter", "anthropic_api"] {
        // A stored approval for another kind of route cannot stand in for the provider grant.
        assert_eq!(
            text_sharing(api, false, "k", Some("k")),
            TextSharing::Provider
        );
        assert_eq!(text_sharing(api, true, "k", None), TextSharing::Granted);
    }
    let claude = route_key(&connection("local_cli", "claude"), false);
    let codex = route_key(&connection("local_cli", "codex"), false);
    let chatgpt = route_key(&connection("chatgpt", "claude"), false);
    assert!(claude != codex && claude != chatgpt);
    for route in ["chatgpt", "local_cli", "something_new"] {
        assert_eq!(text_sharing(route, true, &claude, None), TextSharing::Ask);
        assert_eq!(
            text_sharing(route, true, &claude, Some(&codex)),
            TextSharing::Ask
        );
        assert_eq!(
            text_sharing(route, false, &claude, Some(&claude)),
            TextSharing::Granted
        );
    }
}
/// A ChatGPT approval given for text alone never starts covering screenshots because the
/// model later reports image input: the flip needs a fresh approval that discloses them.
#[test]
fn a_text_approval_does_not_cover_screenshots_after_the_model_gains_images() {
    let chatgpt = SelectionConnection {
        profile_id: "profile".into(),
        model_revision: 1,
        origin: "https://chatgpt.com".into(),
        model: "gpt".into(),
        route: "chatgpt".into(),
        consent_revision: 1,
        connection_nonce: "nonce".into(),
        settings_revision: 1,
    };
    let text_only = route_key(&chatgpt, false);
    let with_images = route_key(&chatgpt, true);
    assert_ne!(text_only, with_images);
    // Approved while the model read text only.
    assert!(!approval_covers_images(&chatgpt, false, Some(&text_only)));
    // The catalog now reports image input: the old approval covers neither.
    assert!(!approval_covers_images(&chatgpt, true, Some(&text_only)));
    assert_eq!(
        text_sharing("chatgpt", false, &with_images, Some(&text_only)),
        TextSharing::Ask
    );
    // Approved again with screenshots disclosed.
    assert!(approval_covers_images(&chatgpt, true, Some(&with_images)));
    assert_eq!(
        text_sharing("chatgpt", false, &with_images, Some(&with_images)),
        TextSharing::Granted
    );
    // A model that stops reading images is never sent one on that approval.
    assert!(!approval_covers_images(&chatgpt, false, Some(&with_images)));
}
#[test]
fn only_a_readable_text_session_composes_without_review() {
    let mut host = ContextualHost {
        session: Some(key(1, 1)),
        source: Some(ContextualSource::ReadableText),
        insert: false,
        image_only: false,
    };
    assert!(host.composes_after_dictation(&key(1, 3)));
    assert!(!host.composes_after_dictation(&key(2, 1)));
    host.source = Some(ContextualSource::Screenshot);
    assert!(!host.composes_after_dictation(&key(1, 3)));
}
/// "Review before inserting" off (the default) pastes a readable-text Command
/// result; on restores the review panel. Screenshots always stop for image review.
#[test]
fn review_toggle_decides_insert_per_session() {
    assert!(!Preferences::default().command_review_before_insert);
    let mut host = ContextualHost {
        session: Some(key(1, 1)),
        source: Some(ContextualSource::ReadableText),
        insert: true,
        image_only: false,
    };
    assert!(host.inserts(&key(1, 4)));
    assert!(!host.inserts(&key(2, 1)), "never another session");
    host.insert = false;
    assert!(!host.inserts(&key(1, 4)), "review before inserting");
    assert!(host.composes_after_dictation(&key(1, 4)));
    host.insert = true;
    host.source = Some(ContextualSource::Screenshot);
    assert!(!host.inserts(&key(1, 4)));
    host.clear();
    assert!(!host.insert && !host.inserts(&key(1, 1)));
}
/// Each missing gate is a specific, fixable fault, never a silent failure.
#[test]
fn command_gates_fail_with_a_specific_fix_in_order() {
    let ready = CommandGates {
        enabled: true,
        screenshot: false,
        model: true,
        accessibility: true,
        screen_recording: false,
    };
    assert!(command_gate(ready).is_ok());
    let code = |g: CommandGates| command_gate(g).unwrap_err().code;
    assert_eq!(
        code(CommandGates {
            enabled: false,
            model: false,
            ..ready
        }),
        "context_setup"
    );
    let no_model = command_gate(CommandGates {
        model: false,
        accessibility: false,
        ..ready
    })
    .unwrap_err();
    assert_eq!(no_model.code, "context_model");
    assert!(no_model.message.contains("Providers"));
    assert_eq!(
        code(CommandGates {
            accessibility: false,
            ..ready
        }),
        "context_accessibility"
    );
    // Screenshots need Screen Recording, not Accessibility.
    let shot = CommandGates {
        screenshot: true,
        accessibility: false,
        ..ready
    };
    assert_eq!(code(shot), "context_screen_recording");
    assert!(command_gate(CommandGates {
        screen_recording: true,
        ..shot
    })
    .is_ok());
}
#[test]
fn missing_screen_text_consent_names_where_to_grant_it() {
    assert!(consent_fault(TextSharing::Local).is_none());
    assert!(consent_fault(TextSharing::Granted).is_none());
    let provider = consent_fault(TextSharing::Provider).unwrap();
    assert_eq!(provider.code, "context_provider_consent");
    assert!(provider.message.contains("Providers"));
    let ask = consent_fault(TextSharing::Ask).unwrap();
    assert_eq!(ask.code, "context_consent");
    assert!(ask.message.contains("General"));
}
#[test]
fn source_mode_never_crosses_into_a_different_session_id() {
    let prefs = Preferences::default();
    let host = ContextualHost {
        session: Some(key(1, 1)),
        source: Some(ContextualSource::Screenshot),
        insert: false,
        image_only: false,
    };
    let mut other = key(1, 1);
    other.session_id = "other".into();
    assert!(!host.active(&other));
    assert_eq!(host.preferences(&other, &prefs), prefs);
}
/// Screenshot sessions add window text only when it is allowed; whether a readable-text press
/// adds a screenshot is `command_vision::decide`'s call, not the plan's.
#[test]
fn context_plan_pairs_text_with_a_screenshot_only_when_text_is_allowed() {
    use ContextualSource::{ReadableText, Screenshot};
    assert_eq!(context_plan(ReadableText, true), ContextPlan::Text);
    assert_eq!(context_plan(ReadableText, false), ContextPlan::Text);
    assert_eq!(context_plan(Screenshot, true), ContextPlan::ImageWithText);
    assert_eq!(context_plan(Screenshot, false), ContextPlan::ImageOnly);
}
/// A Command screenshot is never taken with Command's screen access off, with the settings of
/// the press changed, or with the provider's screenshot sharing off; each says what to fix.
#[test]
fn a_command_screenshot_is_refused_unless_screen_access_and_image_sharing_hold() {
    let open = ScreenshotGate {
        screen_access: true,
        settings_unchanged: true,
        image_sharing: true,
    };
    assert!(screenshot_gate(open).is_ok());
    let refusal = |g| match screenshot_gate(g) {
        Err(CaptureError::Refused(failure)) => failure,
        other => panic!("{g:?} was not refused: {other:?}"),
    };
    let off = refusal(ScreenshotGate {
        screen_access: false,
        settings_unchanged: false,
        image_sharing: false,
    });
    assert_eq!(off.code, "context_setup");
    let changed = refusal(ScreenshotGate {
        settings_unchanged: false,
        ..open
    });
    assert_eq!(changed.code, "context_unavailable");
    let unshared = refusal(ScreenshotGate {
        image_sharing: false,
        ..open
    });
    assert_eq!(unshared.code, "context_provider_consent");
    assert_eq!(unshared.message, screenshot::IMAGE_SHARING_OFF);
}
/// A Command whose app shares no readable text keeps the refusal's own fix (turn on screen
/// access or screenshot sharing); only a capture that was allowed and failed is reported as
/// an unreadable window.
#[test]
fn a_refused_no_text_screenshot_keeps_its_fault_code() {
    let unshared = screenshot_gate(ScreenshotGate {
        screen_access: true,
        settings_unchanged: true,
        image_sharing: false,
    })
    .unwrap_err();
    assert_eq!(no_text_failure(unshared).0.code, "context_provider_consent");
    let off = screenshot_gate(ScreenshotGate {
        screen_access: false,
        settings_unchanged: true,
        image_sharing: true,
    })
    .unwrap_err();
    assert_eq!(no_text_failure(off).0.code, "context_setup");
    let failed = no_text_failure(CaptureError::Failed("Context capture cancelled.".into())).0;
    assert_eq!(failed.code, "context_unavailable");
    assert!(failed.message.contains("shares no readable text"));
    // The Screenshot source path keeps refusals too.
    let refused: ContextFailure = CaptureError::Refused(fault("context_setup", "x")).into();
    assert_eq!(refused.0.code, "context_setup");
}
#[test]
fn transcript_budget_follows_the_route_context_window() {
    use jargon_insertion::thread_extract::{MAX_RENDER_CEILING, MIN_RENDER_BYTES};
    // A 4k-context local model gets a short transcript, never an unsendable one.
    let small = window_render_bytes(4096, 512);
    assert!((MIN_RENDER_BYTES..3200).contains(&small), "{small}");
    assert_eq!(window_render_bytes(1024, 512), MIN_RENDER_BYTES);
    assert_eq!(window_render_bytes(128_000, 2048), MAX_RENDER_CEILING);
    assert!(window_render_bytes(8192, 1024) > small);
}
/// Only an app that exposes no readable text may fall back to a screenshot; a refusal
/// (secure source, missing permission) or a cancellation never does.
#[test]
fn only_a_thin_accessibility_tree_falls_back_to_a_screenshot() {
    use jargon_insertion::window_context::WindowError as E;
    for thin in [E::EmptyWindow, E::UnsupportedWindow, E::Deadline] {
        assert!(thin_ax(Some(thin)), "{thin:?}");
    }
    for refused in [
        E::SensitiveSource,
        E::SourceDenied,
        E::PermissionRequired,
        E::SourceChanged,
        E::Cancelled,
        E::ConsentRequired,
        E::RouteChanged,
        E::Disabled,
    ] {
        assert!(!thin_ax(Some(refused)), "{refused:?}");
    }
    assert!(!thin_ax(None));
}
#[test]
fn only_a_screenshot_session_pairs_window_text() {
    let host = |source| ContextualHost {
        session: Some(key(1, 1)),
        source: Some(source),
        insert: false,
        image_only: false,
    };
    assert!(host(ContextualSource::Screenshot).is_screenshot(&key(1, 5)));
    assert!(!host(ContextualSource::ReadableText).is_screenshot(&key(1, 5)));
    assert!(!host(ContextualSource::Screenshot).is_screenshot(&key(2, 1)));
}
/// A Command that stops for want of a vision model fails its session exactly as the runtime
/// does (clear the Command state, fail with the refusal's fault): the session is Failed with
/// the specific code and the exact message, it has no text for the field, and nothing can be
/// inserted. The pill's error rendering of the same code is tested in `pill`.
#[test]
fn a_vision_refusal_fails_the_session_and_leaves_nothing_to_paste() {
    let mut coordinator = DictationCoordinator::new();
    let session = coordinator.begin("fixture".into(), "model".into()).unwrap();
    let mut host = ContextualHost {
        session: Some(session.clone()),
        source: Some(ContextualSource::ReadableText),
        insert: true,
        image_only: false,
    };
    let refusal =
        command_vision::decide(command_vision::Vision::No, false, true, true).unwrap_err();
    let failure = command_vision::refusal_fault(refusal);
    host.clear();
    assert!(coordinator.fail(&session, failure));
    let snapshot = coordinator.snapshot();
    assert_eq!(snapshot.phase, DictationPhase::Failed);
    let error = snapshot.error.expect("the fault reaches the window");
    assert_eq!(error.code, "context_vision");
    assert_eq!(
        error.message,
        "Please select a vision-capable model to use this capability."
    );
    assert!(!host.inserts(&session) && !host.composes_after_dictation(&session));
    assert!(
        coordinator.text(&session, false).is_err(),
        "no transcript to deliver"
    );
}
/// Only a Command whose window had no text is image-only, and only while it composes.
#[test]
fn only_a_text_command_with_no_window_text_composes_from_the_screenshot_alone() {
    let host = |source, image_only| ContextualHost {
        session: Some(key(1, 1)),
        source: Some(source),
        insert: true,
        image_only,
    };
    assert!(host(ContextualSource::ReadableText, true).composes_image_only(&key(1, 3)));
    assert!(!host(ContextualSource::ReadableText, false).composes_image_only(&key(1, 3)));
    assert!(!host(ContextualSource::Screenshot, true).composes_image_only(&key(1, 3)));
    assert!(!host(ContextualSource::ReadableText, true).composes_image_only(&key(2, 1)));
    let mut cleared = host(ContextualSource::ReadableText, true);
    cleared.clear();
    assert!(!cleared.composes_image_only(&key(1, 3)));
}
