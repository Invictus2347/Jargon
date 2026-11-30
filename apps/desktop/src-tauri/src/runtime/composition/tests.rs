use super::*;

mod rewrite_delivery_tests {
    use super::RewriteStep::*;
    use super::*;
    use CompositionPhase::*;

    /// The owner's rule: Rewrite mode pastes like Dictate, only rewritten.
    #[test]
    fn a_finished_rewrite_is_delivered_not_left_for_review() {
        assert_eq!(
            rewrite_step(true, false, Some(Review), false, false),
            Rewritten
        );
    }

    /// A failed, cancelled, missing or late rewrite must never strand a Ready
    /// draft that blocks the next hotkey press: the transcript goes out instead.
    #[test]
    fn no_rewrite_falls_back_to_the_transcript() {
        for phase in [Some(Failed), Some(Cancelled), None] {
            assert_eq!(rewrite_step(true, false, phase, false, true), Transcript);
        }
        // Could not start (no provider) or hit the deadline, whatever the view says.
        for phase in [Some(Composing), Some(AwaitingSend), Some(Failed), None] {
            assert_eq!(rewrite_step(true, true, phase, false, true), Transcript);
        }
    }

    /// Session authority: a cancelled or superseded session never pastes, even
    /// when its rewrite arrives afterwards.
    #[test]
    fn a_stale_session_delivers_nothing() {
        for phase in [Some(Review), Some(Failed), Some(AwaitingSend), None] {
            for gave_up in [false, true] {
                for parked in [false, true] {
                    assert_eq!(rewrite_step(false, gave_up, phase, parked, true), Drop);
                }
            }
        }
    }

    /// External submission stays an explicit per-provider opt-in.
    #[test]
    fn a_prepared_remote_request_is_sent_only_with_auto_send_on() {
        assert_eq!(
            rewrite_step(true, false, Some(AwaitingSend), false, true),
            Send
        );
        assert_eq!(
            rewrite_step(true, false, Some(AwaitingSend), false, false),
            Park
        );
        // Parked is never sent later behind the user's back, nor timed out from
        // under them while they read the request in Jargon.
        assert_eq!(
            rewrite_step(true, false, Some(AwaitingSend), true, true),
            Wait
        );
        assert_eq!(
            rewrite_step(true, true, Some(AwaitingSend), true, false),
            Wait
        );
        assert_eq!(rewrite_step(true, false, Some(Failed), true, false), Wait);
        // Their manual Send still ends in a delivery that clears the session.
        assert_eq!(
            rewrite_step(true, false, Some(Review), true, false),
            Rewritten
        );
    }

    /// A transcript that goes out because the rewriter is not ready says why.
    #[test]
    fn a_rewriter_that_is_not_ready_is_named_in_the_pill_note() {
        assert_eq!(skipped_note(false, false), "not connected");
        assert_eq!(skipped_note(false, true), "not connected");
        assert_eq!(skipped_note(true, false), "sharing is off");
        assert_eq!(skipped_note(true, true), "rewrite skipped");
    }

    #[test]
    fn an_unfinished_composition_is_left_running() {
        assert_eq!(
            rewrite_step(true, false, Some(Composing), false, true),
            Wait
        );
    }

    /// Every route asks first, including the user's own installed CLI, which is
    /// opt-in and stays off the hotkey path until allowed.
    #[test]
    fn auto_send_defaults_off_for_every_route_including_the_own_cli() {
        let flags = jargon_vault::AutoSend::default();
        assert!(!flags.openai && !flags.anthropic && !flags.openrouter && !flags.chatgpt);
        assert!(!flags.claude_code && !flags.codex);
        assert!(
            !flags.grok
                && !flags.antigravity
                && !flags.gemini
                && !flags.cursor
                && !flags.opencode
                && !flags.copilot
                && !flags.qwen
                && !flags.kimi
        );
        // A profile saved before the per-CLI opt-ins existed still reads, all off.
        let older: jargon_vault::AutoSend =
            serde_json::from_value(serde_json::json!({"claude_code": true})).unwrap();
        assert!(older.claude_code && !older.grok && !older.kimi);
    }

    #[test]
    fn a_failed_send_is_named_on_the_pill_and_kept_in_the_review_in_the_providers_words() {
        assert_eq!(
            failure_note(Some("rate_limited")),
            Some("usage limit reached")
        );
        assert_eq!(failure_note(Some("timeout")), Some("too slow, sent as is"));
        assert_eq!(failure_note(Some("authentication")), Some("sign in again"));
        assert_eq!(failure_note(Some("cancelled")), None);
        assert_eq!(failure_note(None), None);
        assert!(
            provider_failure_message(Some("ChatGPT usage limit reached.".into()))
                .starts_with("ChatGPT usage limit reached.")
        );
        assert!(provider_failure_message(None).contains("Your Original remains available"));
    }

    /// A Command never pastes its spoken instruction: without a usable result it
    /// waits in Jargon's review (still composing) or opens Jargon (failed or needs a choice).
    #[test]
    fn a_command_without_a_result_is_kept_in_jargon_not_pasted() {
        assert_eq!(
            command_fallback(Some(CompositionPhase::Composing)),
            CommandFallback::Review
        );
        for phase in [
            None,
            Some(CompositionPhase::Failed),
            Some(CompositionPhase::Cancelled),
            Some(CompositionPhase::Review),
        ] {
            assert_eq!(command_fallback(phase), CommandFallback::Open);
        }
        // The shared step still says Transcript; settle routes Command away from it.
        assert_eq!(
            rewrite_step(true, true, Some(CompositionPhase::Composing), false, false),
            RewriteStep::Transcript
        );
    }

    /// An "unchanged" result is the spoken instruction itself, so it is never pasted.
    #[test]
    fn a_command_never_pastes_its_instruction_or_an_assumed_result() {
        let none: Vec<String> = vec![];
        assert_eq!(
            command_text(
                Some("Thanks, Thursday works."),
                "proposed",
                "reply to this",
                &none
            ),
            Ok("Thanks, Thursday works.".into())
        );
        assert!(command_text(Some("reply to this"), "unchanged", "reply to this", &none).is_err());
        assert!(command_text(Some(" reply to this "), "proposed", "reply to this", &none).is_err());
        assert!(command_text(None, "needs_choice", "reply to this", &none).is_err());
        assert!(command_text(Some("  "), "proposed", "reply to this", &none).is_err());
        let assumed = vec!["assumptions_require_review".to_string()];
        assert!(command_text(Some("Sure, 3pm."), "proposed", "answer them", &assumed).is_err());
        // Diff flags against the instruction are expected and do not block.
        let diff = vec!["number_changed".to_string()];
        assert!(command_text(Some("Sure, 3pm."), "proposed", "answer them", &diff).is_ok());
    }

    #[test]
    fn taking_over_in_jargon_ends_the_automatic_delivery() {
        let mut state = CompositionState {
            auto: Some(AutoRewrite {
                session_id: "fixture".into(),
                generation: 1,
                focus: None,
                parked: false,
                remember: false,
                command: false,
                auto_prompt: false,
            }),
            ..Default::default()
        };
        // clear() is composition restarting or being invalidated, not a takeover.
        state.clear();
        assert!(state.auto.is_some());
        assert!(
            state.release_auto(),
            "the pill was still showing the rewrite"
        );
        assert!(state.auto.is_none() && !state.release_auto());
    }
}

mod sequence_lifecycle_tests {
    use super::*;
    #[test]
    fn remote_preflight_cancel_is_unbilled_but_consumed_send_remains_uncertain() {
        let mut state = CompositionState {
            view: Some(CompositionView {
                session: DictationKey {
                    session_id: "preflight-fixture".into(),
                    generation: 1,
                    revision_id: 1,
                },
                sequence: 1,
                phase: CompositionPhase::Composing,
                review: None,
                error: None,
                input: None,
                remote_preview: None,
                remote_error: None,
                auto_deliver: false,
            }),
            ..Default::default()
        };
        // The actual Cancel classifier must distinguish async public metadata
        // preparation from an explicit Send even though both show Composing.
        assert!(!state.may_have_dispatched());
        state.view.as_mut().unwrap().phase = CompositionPhase::AwaitingSend;
        assert!(!state.may_have_dispatched());
        state.dispatch_started = true;
        state.view.as_mut().unwrap().phase = CompositionPhase::Composing;
        assert!(state.may_have_dispatched());
        state.view.as_mut().unwrap().phase = CompositionPhase::Review;
        assert!(!state.may_have_dispatched());
        state.view.as_mut().unwrap().phase = CompositionPhase::Composing;
        state.clear();
        assert!(!state.dispatch_started && !state.may_have_dispatched());
        // A fresh preflight on the same state must not inherit the old Send.
        state.view.as_mut().unwrap().phase = CompositionPhase::Composing;
        assert!(!state.may_have_dispatched());
    }
    #[test]
    fn maintenance_keeps_a_monotonic_content_free_tombstone() {
        let key = DictationKey {
            session_id: "fixture".into(),
            generation: 3,
            revision_id: 7,
        };
        let cancel = ComposeCancel::new();
        let mut state = CompositionState {
            view: Some(CompositionView {
                session: key.clone(),
                sequence: 6,
                phase: CompositionPhase::Composing,
                review: None,
                error: Some("old".into()),
                input: None,
                remote_preview: None,
                remote_error: None,
                auto_deliver: false,
            }),
            request: None,
            cancel: Some(cancel.clone()),
            ..Default::default()
        };
        state.clear();
        assert!(cancel.is_cancelled());
        let view = state.view.as_ref().unwrap();
        assert_eq!(view.session, key);
        assert_eq!(view.sequence, 7);
        assert!(matches!(view.phase, CompositionPhase::Cancelled));
        assert!(view.error.is_none() && view.input.is_none() && view.review.is_none());
        state.clear();
        assert_eq!(state.view.as_ref().unwrap().sequence, 8);
    }
}

mod lifecycle_tests {
    use super::*;
    #[test]
    fn clearing_remote_preview_revokes_token_and_retains_content_free_sequence_tombstone() {
        let cancel = ComposeCancel::new();
        let mut state = CompositionState {
            cancel: Some(cancel.clone()),
            view: Some(CompositionView {
                session: DictationKey {
                    session_id: "fixture".into(),
                    generation: 3,
                    revision_id: 7,
                },
                sequence: 6,
                phase: CompositionPhase::AwaitingSend,
                review: None,
                error: Some("old".into()),
                input: None,
                auto_deliver: false,
                remote_error: None,
                remote_preview: Some(jargon_domain::composition_contract::RemotePreview {
                    preview_id: "pending".into(),
                    origin: "https://api.openai.com".into(),
                    model: "fixed".into(),
                    consent_revision: 9,
                    included_classes: vec!["request".into()],
                    wire_bytes: 9,
                    conservative_input_tokens: 9999,
                    reserved_output_tokens: 2048,
                    exact_json: "synthetic".into(),
                    image_metadata: None,
                    image_token_count: None,
                    metadata_only: false,
                }),
            }),
            ..CompositionState::default()
        };
        state.clear();
        assert!(cancel.is_cancelled());
        let view = state.view.as_ref().unwrap();
        assert_eq!(view.sequence, 7);
        assert!(matches!(view.phase, CompositionPhase::Cancelled));
        assert!(
            view.remote_preview.is_none()
                && view.error.is_none()
                && view.input.is_none()
                && view.review.is_none()
        );
        assert!(state.pending_remote.is_none() && state.request.is_none());
        state.clear();
        assert_eq!(state.view.as_ref().unwrap().sequence, 8);
    }
}

mod screenshot_tests {
    use super::*;
    use jargon_domain::composition_contract::CompositionInput;
    fn key(revision_id: u32) -> DictationKey {
        DictationKey {
            session_id: "session".into(),
            generation: 1,
            revision_id,
        }
    }
    fn state(screenshot: bool, dispatched: bool) -> CompositionState {
        CompositionState {
            view: Some(CompositionView {
                remote_preview: None,
                remote_error: None,
                session: key(1),
                sequence: 1,
                phase: CompositionPhase::Composing,
                review: None,
                error: None,
                input: Some(CompositionInput {
                    copy_only: false,
                    profile: None,
                    baseline: String::new(),
                    level: jargon_compose::Level::Low,
                    perspective: "auto".into(),
                    route: "route".into(),
                    model: "model".into(),
                    screenshot,
                }),
                auto_deliver: false,
            }),
            dispatch_started: dispatched,
            ..CompositionState::default()
        }
    }
    /// The delivery and history marks come from the prepared request, and a delivery claims a
    /// screenshot was sent only once that request was dispatched.
    #[test]
    fn a_screenshot_is_reported_only_for_the_dispatched_request_that_carried_it() {
        assert!(state(true, true).sent_screenshot(&key(1)));
        assert!(!state(true, false).sent_screenshot(&key(1)));
        assert!(state(true, false).request_screenshot(&key(1)));
        assert!(!state(false, true).sent_screenshot(&key(1)));
        assert!(!state(false, true).request_screenshot(&key(1)));
        // Another session's request never marks this one.
        assert!(!state(true, true).sent_screenshot(&key(2)));
        assert!(!CompositionState::default().request_screenshot(&key(1)));
    }
}
