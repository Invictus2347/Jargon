use super::bindings::*;
use super::menu::*;
use super::reducer::*;
use super::worker::*;
use super::*;
use jargon_vault::ShortcutBehavior;
use std::str::FromStr;
use tauri_plugin_global_shortcut::Shortcut;
const PHASES: [DictationPhase; 9] = [
    DictationPhase::Idle,
    DictationPhase::RequestingPermission,
    DictationPhase::LoadingModel,
    DictationPhase::Arming,
    DictationPhase::Recording,
    DictationPhase::Transcribing,
    DictationPhase::Ready,
    DictationPhase::Cancelled,
    DictationPhase::Failed,
];
/// A recording session publishes many snapshots in one phase; the tray menu
/// (a blocking main-thread call per item) is touched once per real change.
#[test]
fn repeated_snapshots_apply_the_tray_menu_once() {
    let mut sync = MenuSync::default();
    let mut applied = 0;
    for phase in [
        DictationPhase::Idle,
        DictationPhase::Arming,
        DictationPhase::Recording,
        DictationPhase::Recording,
        DictationPhase::Recording,
        DictationPhase::Transcribing,
        DictationPhase::Transcribing,
        DictationPhase::Ready,
        DictationPhase::Ready,
    ] {
        if sync.next(MenuView::of(&phase, false)).is_some() {
            applied += 1;
        }
    }
    // Idle, Arming, Recording, Transcribing, Ready: five views for nine snapshots.
    assert_eq!(applied, 5);
    // A capability change alone is applied; a forced-off menu is re-applied in full.
    assert!(sync
        .next(MenuView::of(&DictationPhase::Ready, true))
        .is_some());
    assert!(sync
        .next(MenuView::of(&DictationPhase::Ready, true))
        .is_none());
    sync.forget();
    assert!(sync
        .next(MenuView::of(&DictationPhase::Ready, true))
        .is_some());
    // Idle and Failed share a view, so Failed -> Idle costs nothing.
    assert_eq!(
        MenuView::of(&DictationPhase::Idle, false),
        MenuView::of(&DictationPhase::Failed, false)
    );
    assert_eq!(
        MenuView::of(&DictationPhase::Ready, false).action,
        "Review draft\u{2026}"
    );
}
#[test]
fn the_worker_sleeps_until_its_nearest_deadline() {
    let now = Instant::now();
    let ms = Duration::from_millis;
    assert_eq!(wake_after(now, false, &[None, None, None]), IDLE_WAKE);
    assert_eq!(wake_after(now, true, &[None, None, None]), HELD_WAKE);
    // A pill flash due in 300 ms wakes the worker then, not 80 ms granules after.
    assert_eq!(
        wake_after(now, false, &[Some(now + ms(300)), None]),
        ms(300)
    );
    // A deadline already past never blocks, and the nearest one wins.
    assert_eq!(
        wake_after(now, false, &[Some(now), Some(now + ms(5))]),
        ms(0)
    );
    assert_eq!(
        wake_after(now, true, &[Some(now + ms(40)), Some(now + ms(900))]),
        ms(40)
    );
    // A far deadline never lengthens the held-key check.
    assert_eq!(wake_after(now, true, &[Some(now + ms(900))]), HELD_WAKE);
}
#[test]
fn toggle_triggers_never_cancel_and_never_dead_end() {
    use crate::external::Verb;
    for phase in PHASES {
        let action = shortcut_action(&phase);
        assert!(
            !matches!(action, Some(ShellAction::Cancel)),
            "only Escape discards: {phase:?}"
        );
        // Nothing in flight (including a parked draft) means a press starts.
        assert_eq!(
            matches!(action, Some(ShellAction::Start)),
            !active(&phase),
            "{phase:?}"
        );
        // Transcription already under way is left alone, not thrown away.
        assert_eq!(action.is_none(), phase == DictationPhase::Transcribing);
        let external = external_action(Verb::Toggle, &phase);
        assert_eq!(
            std::mem::discriminant(&external),
            std::mem::discriminant(&action)
        );
    }
}
#[test]
fn external_start_and_stop_are_no_ops_in_the_wrong_phase() {
    use crate::external::Verb;
    for phase in PHASES {
        // Stop is accepted while the microphone is starting: the runtime
        // defers it until audio exists instead of refusing or cancelling.
        let stoppable = matches!(
            phase,
            DictationPhase::RequestingPermission
                | DictationPhase::LoadingModel
                | DictationPhase::Arming
                | DictationPhase::Recording
        );
        assert_eq!(
            matches!(
                external_action(Verb::Start, &phase),
                Some(ShellAction::Start)
            ),
            !active(&phase),
            "start in {phase:?}"
        );
        assert_eq!(
            matches!(external_action(Verb::Stop, &phase), Some(ShellAction::Stop)),
            stoppable,
            "stop in {phase:?}"
        );
        assert!(!matches!(
            external_action(Verb::Start, &phase),
            Some(ShellAction::Stop | ShellAction::Cancel)
        ));
    }
}
#[test]
fn contextual_default_is_a_non_colliding_key_and_collisions_are_rejected() {
    let mut prefs = Preferences::default();
    assert!(parse_contextual(&prefs).unwrap().is_some());
    prefs.contextual_shortcut = Some(prefs.dictation_shortcut.clone());
    assert!(parse_contextual(&prefs).is_err());
    prefs.contextual_shortcut = Some(prefs.cancel_shortcut.clone());
    assert!(parse_contextual(&prefs).is_err());
    prefs.contextual_shortcut = Some("KeyK".into());
    assert!(parse_contextual(&prefs).is_err());
    prefs.contextual_shortcut = Some("Control+Shift+KeyK".into());
    assert!(parse_contextual(&prefs).unwrap().is_some());
}
#[test]
fn dictation_accepts_a_modifier_only_chord_but_not_one_modifier() {
    let mut prefs = Preferences {
        dictation_shortcut: "Alt+Super".into(),
        ..Preferences::default()
    };
    let chord = parse_dictation(&prefs).unwrap();
    assert!(
        chord.carbon.is_none(),
        "a modifier-only chord is watched by the key tap"
    );
    assert_eq!(chord.combo, keys::parse("Option+Command").unwrap());
    // A chord never collides with the key-based cancel and contextual shortcuts.
    assert!(parse_cancel(&prefs).is_ok());
    prefs.contextual_shortcut = Some("Control+Shift+KeyK".into());
    assert!(parse_contextual(&prefs).unwrap().is_some());
    // The cancel shortcut cannot itself be a chord.
    prefs.cancel_shortcut = "Alt+Super".into();
    assert!(parse_cancel(&prefs).is_err());
    prefs.cancel_shortcut = "Escape".into();
    prefs.dictation_shortcut = "Alt".into();
    assert!(parse_dictation(&prefs).is_err());
    prefs.dictation_shortcut = "Alt+Space".into();
    assert!(parse_dictation(&prefs).unwrap().carbon.is_some());
}
#[test]
fn every_new_kind_of_shortcut_is_accepted_and_only_carbon_misfits_use_the_tap() {
    for (value, carbon) in [
        ("Alt+Semicolon", true),
        ("Super+Shift+F13", true),
        ("Fn+J", false),
        ("RightAlt+RightSuper", false),
        ("CapsLock+Shift", false),
        ("J+K", false),
    ] {
        let prefs = Preferences {
            dictation_shortcut: value.into(),
            ..Preferences::default()
        };
        let binding = parse_dictation(&prefs).unwrap_or_else(|e| panic!("{value}: {e}"));
        assert_eq!(binding.carbon.is_some(), carbon, "{value}");
        // The same keys are accepted in every entry slot.
        let prefs = Preferences {
            prompt_shortcut: Some(value.into()),
            ..Preferences::default()
        };
        assert!(parse_modes(&prefs).unwrap()[1].is_some(), "{value}");
    }
    // A single bare key still fires while typing, so it is refused.
    let prefs = Preferences {
        dictation_shortcut: "J".into(),
        ..Preferences::default()
    };
    assert!(parse_dictation(&prefs).is_err());
}
#[test]
fn a_side_specific_key_collides_with_the_generic_one_it_shadows() {
    let prefs = Preferences {
        dictation_shortcut: "RightAlt+Space".into(),
        prompt_shortcut: Some("Option+Space".into()),
        ..Preferences::default()
    };
    assert!(parse_modes(&prefs).is_err());
    let prefs = Preferences {
        dictation_shortcut: "RightAlt+Space".into(),
        prompt_shortcut: Some("LeftAlt+Space".into()),
        ..Preferences::default()
    };
    assert!(parse_modes(&prefs).is_ok());
    let prefs = Preferences {
        dictation_shortcut: "J+K".into(),
        contextual_shortcut: Some("K+J".into()),
        ..Preferences::default()
    };
    assert!(parse_contextual(&prefs).is_err());
}
#[test]
fn tap_edges_drive_every_entry_like_its_carbon_key() {
    let mut keys = EntryReducer::new(ShortcutBehavior::Hold);
    let mut started = [false; 4];
    let mut held = None;
    let idle = DictationPhase::Idle;
    let press = tap_edge(
        &mut keys,
        &mut started,
        &mut held,
        EntryTrigger::Prompt,
        chord::Edge::Pressed,
        &idle,
    );
    assert!(matches!(
        press,
        Some(ShellAction::HeldStart {
            entry: Some(jargon_domain::session_entry::ModeEntry::Prompt),
            ..
        })
    ));
    assert!(held.is_some());
    let release = tap_edge(
        &mut keys,
        &mut started,
        &mut held,
        EntryTrigger::Prompt,
        chord::Edge::Released,
        &DictationPhase::Recording,
    );
    assert!(matches!(release, Some(ShellAction::HeldStop(_))));
    assert!(held.is_none());
    // A press that turns out to be typing discards only what it started.
    tap_edge(
        &mut keys,
        &mut started,
        &mut held,
        EntryTrigger::Command,
        chord::Edge::Pressed,
        &idle,
    );
    assert!(matches!(
        tap_edge(
            &mut keys,
            &mut started,
            &mut held,
            EntryTrigger::Command,
            chord::Edge::Cancelled,
            &DictationPhase::Arming,
        ),
        Some(ShellAction::Cancel)
    ));
    assert!(keys.owner.is_none() && held.is_none());
    // A cancel for a press that started nothing does nothing.
    assert!(tap_edge(
        &mut keys,
        &mut started,
        &mut held,
        EntryTrigger::Selected,
        chord::Edge::Cancelled,
        &idle,
    )
    .is_none());
}
#[test]
fn shipped_default_shortcuts_parse_and_never_collide() {
    let prefs = Preferences::default();
    assert!(parse_dictation(&prefs).unwrap().carbon.is_some());
    let command = parse_contextual(&prefs).unwrap().unwrap();
    let [plain, prompt] = parse_modes(&prefs).unwrap();
    let prompt = prompt.unwrap();
    assert!(plain.is_none());
    let ids = [
        dictation_id(&prefs).unwrap().unwrap(),
        parse_cancel(&prefs).unwrap().id(),
        command.id().unwrap(),
        prompt.id().unwrap(),
    ];
    for (index, id) in ids.iter().enumerate() {
        assert!(!ids[index + 1..].contains(id));
    }
}
fn capture_test_status() -> ShellStatus {
    ShellStatus {
        shortcut: "Control+Shift+Space".into(),
        shortcut_registered: true,
        shortcut_error: None,
        plain_shortcut_registered: true,
        prompt_shortcut_registered: true,
        mode_shortcut_error: None,
        contextual_shortcut_registered: true,
        contextual_shortcut_error: None,
        contextual_label: None,
        contextual_session: None,
        cancel_shortcut_error: None,
        panel_error: None,
        login_status: LoginItemStatus::NotRegistered,
        jargon_available: false,
        key_labels: Default::default(),
    }
}

fn capture_test_bindings() -> EntryBindings {
    [
        "Control+Shift+Space",
        "Control+Shift+C",
        "Control+Shift+L",
        "Control+Shift+P",
    ]
    .map(|value| Some(Shortcut::from_str(value).unwrap()))
}

#[test]
fn capture_recovery_reports_partial_failure_and_retries_only_missing_keys() {
    use std::cell::RefCell;
    let wanted = capture_test_bindings();
    let mut live = wanted;
    let registry = RefCell::new(
        wanted
            .into_iter()
            .flatten()
            .map(|key| key.id())
            .collect::<Vec<_>>(),
    );
    assert!(release_capture_bindings(&mut live, &|_, key| {
        registry.borrow_mut().retain(|id| *id != key.id());
        Ok(())
    })
    .is_empty());
    assert_eq!(live, [None; 4]);
    assert!(registry.borrow().is_empty());
    let mut status = capture_test_status();
    update_capture_status(&mut status, &live, &[]);
    assert!(!status.shortcut_registered && !status.prompt_shortcut_registered);
    assert!(!status.contextual_shortcut_registered && !status.plain_shortcut_registered);

    let failures = restore_capture_bindings(&mut live, wanted, &|slot, key| {
        if slot == 0 || slot == 3 {
            return Err(registration_failure(
                Some(if slot == 0 { "Dictation" } else { "Prompt" }),
                Some(if slot == 0 {
                    "Control+Shift+Space"
                } else {
                    "Control+Shift+P"
                }),
            ));
        }
        assert!(!registry.borrow().contains(&key.id()));
        registry.borrow_mut().push(key.id());
        Ok(())
    });
    update_capture_status(&mut status, &live, &failures);
    assert_eq!(live, [None, wanted[1], wanted[2], None]);
    assert!(!status.shortcut_registered && !status.prompt_shortcut_registered);
    assert!(status.contextual_shortcut_registered && status.plain_shortcut_registered);
    assert!(status
        .shortcut_error
        .as_deref()
        .unwrap()
        .starts_with("Dictation shortcut"));
    assert!(status
        .mode_shortcut_error
        .as_deref()
        .unwrap()
        .starts_with("Prompt shortcut"));
    assert!(status.contextual_shortcut_error.is_none());

    // A later recorder recovery succeeds once the other app releases the keys.
    let attempted = RefCell::new(vec![]);
    let failures = restore_capture_bindings(&mut live, wanted, &|slot, key| {
        attempted.borrow_mut().push(slot);
        assert!(!registry.borrow().contains(&key.id()));
        registry.borrow_mut().push(key.id());
        Ok(())
    });
    assert_eq!(*attempted.borrow(), vec![0, 3]);
    assert!(failures.is_empty());
    assert_eq!(live, wanted);
    assert_eq!(registry.borrow().len(), 4);
    update_capture_status(&mut status, &live, &failures);
    assert!(status.shortcut_registered && status.prompt_shortcut_registered);
    assert!(status.shortcut_error.is_none() && status.mode_shortcut_error.is_none());
}

#[test]
fn capture_release_failure_quarantines_lost_native_handle_until_restart() {
    use std::cell::RefCell;
    let wanted = capture_test_bindings();
    let mut live = wanted;
    let ids = wanted
        .into_iter()
        .flatten()
        .map(|key| key.id())
        .collect::<Vec<_>>();
    let registered = RefCell::new(ids.clone());
    let handles = RefCell::new(ids);
    let unregister = |slot, key: Shortcut| {
        assert_ne!(slot, 1, "must never retry a lost native handle");
        assert!(handles.borrow().contains(&key.id()));
        handles.borrow_mut().retain(|id| *id != key.id());
        registered.borrow_mut().retain(|id| *id != key.id());
        Ok(())
    };
    let entries = std::cell::RefCell::new(EntryRegistrations {
        live: wanted.into_iter().flatten().collect(),
        faults: vec![],
    });
    let release_faults = release_capture_bindings(&mut live, &|slot, key| {
        entries.borrow_mut().unregister(key, &|key| {
            if slot == 1 {
                // global-hotkey removes its handle before the OS reports failure.
                handles.borrow_mut().retain(|id| *id != key.id());
                return Err(
                    "Command registration is uncertain. Restart Jargon before changing shortcuts."
                        .into(),
                );
            }
            unregister(slot, key)
        })
    });
    assert_eq!(live, [None; 4]);
    assert_eq!(*registered.borrow(), vec![wanted[1].unwrap().id()]);
    assert!(handles.borrow().is_empty());
    let mut status = capture_test_status();
    update_capture_status(&mut status, &live, &release_faults);
    assert!(!status.contextual_shortcut_registered);
    assert!(status
        .contextual_shortcut_error
        .as_deref()
        .unwrap()
        .contains("Restart Jargon"));

    let register = |slot, key: Shortcut| {
        assert_ne!(
            slot, 1,
            "must never register a key with uncertain native ownership"
        );
        assert!(!registered.borrow().contains(&key.id()));
        registered.borrow_mut().push(key.id());
        handles.borrow_mut().push(key.id());
        Ok(())
    };
    // Recovery and another full recorder cycle leave the uncertain key alone.
    for _ in 0..2 {
        let failures = restore_capture_bindings(&mut live, wanted, &|slot, key| {
            entries
                .borrow_mut()
                .register(key, &|key| register(slot, key))
        });
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, 1);
        assert_eq!(live, [wanted[0], None, wanted[2], wanted[3]]);
        assert_eq!(registered.borrow().len(), 4);
        assert_eq!(handles.borrow().len(), 3);
        update_capture_status(&mut status, &live, &release_faults);
        assert!(!status.contextual_shortcut_registered);
        assert!(status
            .contextual_shortcut_error
            .as_deref()
            .unwrap()
            .contains("Restart Jargon"));
        assert!(status.shortcut_registered && status.prompt_shortcut_registered);
        assert_eq!(
            trigger_for(
                wanted[1].unwrap().id(),
                live[0],
                live[1],
                [live[2], live[3]]
            ),
            None
        );
        assert!(release_capture_bindings(&mut live, &|slot, key| {
            entries
                .borrow_mut()
                .unregister(key, &|key| unregister(slot, key))
        })
        .is_empty());
    }
}

#[test]
fn configure_after_failed_capture_recovery_retries_the_missing_optional_binding() {
    use std::cell::RefCell;
    let wanted = capture_test_bindings();
    let mut live = [None; 4];
    let failures = restore_capture_bindings(&mut live, wanted, &|slot, _| {
        if slot == 3 {
            Err("Prompt refused".into())
        } else {
            Ok(())
        }
    });
    assert_eq!(failures, vec![(3, "Prompt refused".into())]);
    let old = live.into_iter().flatten().collect::<Vec<_>>();
    let attempted = RefCell::new(vec![]);
    let (optional, failures, added) =
        register_optional([wanted[1], wanted[2], wanted[3]], &old, &|key| {
            attempted.borrow_mut().push(key.id());
            Ok(())
        });
    assert!(failures.is_empty());
    assert_eq!(optional, [wanted[1], wanted[2], wanted[3]]);
    assert_eq!(added, vec![wanted[3].unwrap()]);
    assert_eq!(*attempted.borrow(), vec![wanted[3].unwrap().id()]);
}

#[test]
fn capture_preserves_pending_tap_error_until_the_tap_is_active() {
    let accelerator = "Alt+Super";
    let pending = tap_inactive("Dictation", accelerator, false);
    let taps: TapSlots = [
        Some((keys::parse(accelerator).unwrap(), accelerator.into())),
        None,
        None,
        None,
    ];
    let mut status = capture_test_status();
    status.shortcut_error = Some(pending.clone());
    // Carbon recovery owns no dictation key here and must not clear the reason.
    update_capture_status(&mut status, &[None; 4], &[]);
    assert!(!status.shortcut_registered);
    assert_eq!(status.shortcut_error.as_deref(), Some(pending.as_str()));
    apply_tap_status(&mut status, &taps, false, false, None);
    assert!(!status.shortcut_registered);
    assert_eq!(status.shortcut_error.as_deref(), Some(pending.as_str()));
    apply_tap_status(&mut status, &taps, true, true, None);
    assert!(status.shortcut_registered);
    assert!(status.shortcut_error.is_none());
}

#[test]
fn a_carbon_release_fault_stays_the_headline_after_the_tap_goes_live() {
    let [Some(a), Some(b), Some(c), _] = capture_test_bindings() else {
        unreachable!()
    };
    // Dictation is a tap shortcut; Command and Plain are Carbon keys.
    let (entries, native) = FakeNativeEntries::new(&[a, b]);
    native.fail_unregister.set(Some(b.id()));
    let register = |key| {
        entries
            .borrow_mut()
            .register(key, &|key| native.register(key))
    };
    let unregister = |key| {
        entries
            .borrow_mut()
            .unregister(key, &|key| native.unregister(key))
    };
    let error = switch_bindings(&[a, b], &[a, c], &register, &unregister).unwrap_err();
    let mut slots = [None, Some(a), Some(b), None];
    let mut status = capture_test_status();
    reconcile_entry_status(&entries.borrow(), &mut slots, &mut status, Some(&error));
    assert_eq!(slots, [None, Some(a), None, None]);
    let accelerator = "J+K";
    let taps: TapSlots = [
        Some((keys::parse(accelerator).unwrap(), accelerator.into())),
        None,
        None,
        None,
    ];
    apply_tap_status(
        &mut status,
        &taps,
        true,
        true,
        entries.borrow().fault_message(),
    );
    assert!(status.shortcut_registered, "the tap dictation is live");
    assert!(status
        .shortcut_error
        .as_deref()
        .unwrap()
        .contains("Restart Jargon"));
    assert!(!status.plain_shortcut_registered);
    // The quarantined key is never touched again, by any path.
    let before = native.calls.borrow().len();
    assert!(register(b).is_err() && unregister(b).is_err());
    assert_eq!(native.calls.borrow().len(), before);
}

#[test]
fn accessibility_retry_waits_until_recorder_recovery_finishes() {
    let now = Instant::now();
    assert!(!shortcut_retry_due(
        true,
        Some(now + CAPTURE_LIMIT),
        now,
        now
    ));
    // Even an expired deadline remains suspended until recovery removes it.
    assert!(!shortcut_retry_due(true, Some(now), now, now));
    assert!(shortcut_retry_due(true, None, now, now));
    assert!(!shortcut_retry_due(false, None, now, now));
    assert!(!shortcut_retry_due(
        true,
        None,
        now + Duration::from_secs(2),
        now
    ));
}

/// Models global-hotkey's macOS behavior: the handle disappears before an
/// OS release failure, and a second release without that handle reports Ok.
struct FakeNativeEntries {
    registered: std::cell::RefCell<Vec<u32>>,
    handles: std::cell::RefCell<Vec<u32>>,
    refuse_register: std::cell::Cell<Option<u32>>,
    fail_unregister: std::cell::Cell<Option<u32>>,
    calls: std::cell::RefCell<Vec<(bool, u32)>>,
}
impl FakeNativeEntries {
    fn new(keys: &[Shortcut]) -> (std::cell::RefCell<EntryRegistrations>, Self) {
        let ids = keys.iter().map(Shortcut::id).collect::<Vec<_>>();
        (
            std::cell::RefCell::new(EntryRegistrations {
                live: keys.to_vec(),
                faults: vec![],
            }),
            Self {
                registered: std::cell::RefCell::new(ids.clone()),
                handles: std::cell::RefCell::new(ids),
                refuse_register: std::cell::Cell::new(None),
                fail_unregister: std::cell::Cell::new(None),
                calls: std::cell::RefCell::new(vec![]),
            },
        )
    }
    fn register(&self, key: Shortcut) -> Result<(), String> {
        self.calls.borrow_mut().push((true, key.id()));
        if self.refuse_register.get() == Some(key.id()) {
            return Err("Registration refused".into());
        }
        assert!(
            !self.registered.borrow().contains(&key.id()),
            "duplicate native registration"
        );
        self.registered.borrow_mut().push(key.id());
        self.handles.borrow_mut().push(key.id());
        Ok(())
    }
    fn unregister(&self, key: Shortcut) -> Result<(), String> {
        self.calls.borrow_mut().push((false, key.id()));
        if !self.handles.borrow().contains(&key.id()) {
            return Ok(());
        }
        self.handles.borrow_mut().retain(|id| *id != key.id());
        if self.fail_unregister.get() == Some(key.id()) {
            return Err("Native release failed".into());
        }
        self.registered.borrow_mut().retain(|id| *id != key.id());
        Ok(())
    }
}

#[test]
fn configure_release_fault_reconciles_old_slots_and_never_retries_lost_handle() {
    let [Some(a), Some(b), Some(c), _] = capture_test_bindings() else {
        unreachable!()
    };
    let (entries, native) = FakeNativeEntries::new(&[a, b]);
    native.fail_unregister.set(Some(b.id()));
    let register = |key| {
        entries
            .borrow_mut()
            .register(key, &|key| native.register(key))
    };
    let unregister = |key| {
        entries
            .borrow_mut()
            .unregister(key, &|key| native.unregister(key))
    };
    let error = switch_bindings(&[a, b], &[c], &register, &unregister).unwrap_err();
    let mut slots = [Some(a), Some(b), None, None];
    let mut status = capture_test_status();
    reconcile_entry_status(&entries.borrow(), &mut slots, &mut status, Some(&error));
    assert_eq!(slots, [Some(a), None, None, None]);
    assert!(status.shortcut_registered);
    assert!(!status.contextual_shortcut_registered);
    assert!(status
        .shortcut_error
        .as_deref()
        .unwrap()
        .contains("Restart Jargon"));
    assert_eq!(entries.borrow().live, vec![a]);
    let before = native.calls.borrow().len();
    assert!(unregister(b).is_err());
    assert!(register(b).is_err());
    assert_eq!(native.calls.borrow().len(), before);
    assert!(release_capture_bindings(&mut slots, &|_, key| unregister(key)).is_empty());
    let faults = restore_capture_bindings(&mut slots, [Some(a), Some(b), None, None], &|_, key| {
        register(key)
    });
    assert_eq!(faults.len(), 1);
    assert_eq!(slots, [Some(a), None, None, None]);
    assert_eq!(
        native
            .calls
            .borrow()
            .iter()
            .filter(|(_, id)| *id == b.id())
            .count(),
        1
    );
}

#[test]
fn failed_rollback_registration_is_absent_and_capture_can_retry_healthy_identity() {
    let [Some(a), Some(b), Some(c), _] = capture_test_bindings() else {
        unreachable!()
    };
    let (entries, native) = FakeNativeEntries::new(&[a, b]);
    native.fail_unregister.set(Some(b.id()));
    native.refuse_register.set(Some(a.id()));
    let register = |key| {
        entries
            .borrow_mut()
            .register(key, &|key| native.register(key))
    };
    let unregister = |key| {
        entries
            .borrow_mut()
            .unregister(key, &|key| native.unregister(key))
    };
    let error = switch_bindings(&[a, b], &[c], &register, &unregister).unwrap_err();
    let mut slots = [Some(a), Some(b), None, None];
    let mut status = capture_test_status();
    reconcile_entry_status(&entries.borrow(), &mut slots, &mut status, Some(&error));
    assert_eq!(slots, [None; 4]);
    assert!(!status.shortcut_registered && !status.contextual_shortcut_registered);
    native.refuse_register.set(None);
    let faults = restore_capture_bindings(&mut slots, [Some(a), Some(b), None, None], &|_, key| {
        register(key)
    });
    assert_eq!(faults.len(), 1);
    assert_eq!(slots, [Some(a), None, None, None]);
    assert_eq!(entries.borrow().live, vec![a]);
    assert_eq!(
        native
            .calls
            .borrow()
            .iter()
            .filter(|(_, id)| *id == b.id())
            .count(),
        1
    );
}

#[test]
fn optional_cleanup_fault_is_visible_even_without_a_saved_slot_and_is_not_repeated() {
    let [Some(a), Some(b), Some(c), _] = capture_test_bindings() else {
        unreachable!()
    };
    let (entries, native) = FakeNativeEntries::new(&[a]);
    native.refuse_register.set(Some(c.id()));
    native.fail_unregister.set(Some(b.id()));
    let register = |key| {
        entries
            .borrow_mut()
            .register(key, &|key| native.register(key))
    };
    let unregister = |key| {
        entries
            .borrow_mut()
            .unregister(key, &|key| native.unregister(key))
    };
    let (_, failures, pre_added) = register_optional([Some(b), Some(c), None], &[a], &register);
    assert!(blocking_failure(true, &[true, true, false], &failures).is_some());
    assert_eq!(pre_added, vec![b]);
    assert!(unregister(b).is_err());
    let before = native.calls.borrow().len();
    assert!(unregister(b).is_err());
    assert!(register(b).is_err());
    assert_eq!(native.calls.borrow().len(), before);
    let mut slots = [Some(a), None, None, None];
    let mut status = capture_test_status();
    reconcile_entry_status(
        &entries.borrow(),
        &mut slots,
        &mut status,
        Some("Optional edit refused"),
    );
    assert_eq!(slots, [Some(a), None, None, None]);
    assert!(status.shortcut_registered);
    assert!(status
        .shortcut_error
        .as_deref()
        .unwrap()
        .contains("Restart Jargon"));
    assert!(native.registered.borrow().contains(&b.id()));
    assert!(!native.handles.borrow().contains(&b.id()));
}

#[test]
fn failed_login_rollback_keeps_known_orphan_for_later_configure_cleanup() {
    let [Some(a), _, Some(c), _] = capture_test_bindings() else {
        unreachable!()
    };
    let (entries, native) = FakeNativeEntries::new(&[a]);
    let register = |key| {
        entries
            .borrow_mut()
            .register(key, &|key| native.register(key))
    };
    let unregister = |key| {
        entries
            .borrow_mut()
            .unregister(key, &|key| native.unregister(key))
    };
    switch_bindings(&[a], &[c], &register, &unregister).unwrap();
    // Login update fails, then the old shortcut is refused during rollback.
    native.refuse_register.set(Some(a.id()));
    let error = switch_bindings(&[c], &[a], &register, &unregister).unwrap_err();
    let mut slots = [Some(a), None, None, None];
    let mut status = capture_test_status();
    reconcile_entry_status(&entries.borrow(), &mut slots, &mut status, Some(&error));
    assert_eq!(slots, [None; 4]);
    assert!(!status.shortcut_registered);
    assert_eq!(entries.borrow().live, vec![c]);
    assert!(entries.borrow().fault_message().is_none());
    // The next configure uses ALL confirmed-live keys, not only dispatch slots.
    native.refuse_register.set(None);
    let old = entries.borrow().live.clone();
    switch_bindings(&old, &[a], &register, &unregister).unwrap();
    assert_eq!(entries.borrow().live, vec![a]);
    assert_eq!(*native.registered.borrow(), vec![a.id()]);
    assert!(!native.registered.borrow().contains(&c.id()));
}

#[test]
fn a_refused_optional_key_drops_only_its_own_slot_and_error() {
    use std::cell::RefCell;
    let command = Shortcut::from_str("Control+Shift+C").unwrap();
    let plain = Shortcut::from_str("Control+Shift+L").unwrap();
    let prompt = Shortcut::from_str("Control+Shift+P").unwrap();
    let registered = RefCell::new(vec![]);
    let register = |key: Shortcut| {
        if key.id() == prompt.id() {
            return Err("Prompt refused".to_string());
        }
        registered.borrow_mut().push(key.id());
        Ok(())
    };
    let wanted = [Some(command), Some(plain), Some(prompt)];
    let (live, failures, added) = register_optional(wanted, &[], &register);
    assert_eq!(live, [Some(command), Some(plain), None]);
    assert_eq!(failures, vec![(2, "Prompt refused".to_string())]);
    assert_eq!(added.len(), 2);
    assert_eq!(*registered.borrow(), vec![command.id(), plain.id()]);
    // Keys that are already live are kept without registering again.
    registered.borrow_mut().clear();
    let (live, failures, added) = register_optional(wanted, &[command, plain], &register);
    assert_eq!(live, [Some(command), Some(plain), None]);
    assert_eq!(failures.len(), 1);
    assert!(added.is_empty() && registered.borrow().is_empty());
}
#[test]
fn a_stored_refused_optional_key_never_blocks_an_unrelated_save() {
    let refused = vec![(2_usize, "Prompt refused".to_string())];
    // Unrelated save: Prompt is unchanged, so the save goes through.
    assert_eq!(
        blocking_failure(true, &[false, false, false], &refused),
        None
    );
    // Startup is never blocked either.
    assert_eq!(
        blocking_failure(false, &[false, false, true], &refused),
        None
    );
    // Editing the refused shortcut itself reports its error to the user.
    assert_eq!(
        blocking_failure(true, &[false, false, true], &refused),
        Some(&"Prompt refused".to_string())
    );
    // Editing a different optional shortcut does not surface Prompt's error.
    assert_eq!(
        blocking_failure(true, &[true, false, false], &refused),
        None
    );
    assert_eq!(blocking_failure(true, &[true, true, true], &[]), None);
}
#[test]
fn registration_failures_name_the_shortcut_that_was_refused() {
    let message = registration_failure(Some("Prompt"), Some("Control+Shift+P"));
    assert!(message.starts_with("Prompt shortcut ("));
    assert!(message.contains("could not be registered"));
    assert!(message.contains(&crate::shortcut_label::display("Control+Shift+P")));
    assert!(registration_failure(Some("Command"), None).starts_with("Command shortcut could"));
    assert!(registration_failure(None, None).starts_with("A shortcut could"));
}
#[test]
fn contextual_binding_collision_preserves_old_keys() {
    use std::cell::RefCell;
    let old = Shortcut::from_str("Control+KeyA").unwrap();
    let first = Shortcut::from_str("Control+KeyB").unwrap();
    let collision = Shortcut::from_str("Control+KeyC").unwrap();
    let registered = RefCell::new(vec![old.id()]);
    let register = |key: Shortcut| {
        if key.id() == collision.id() {
            return Err("occupied".into());
        }
        registered.borrow_mut().push(key.id());
        Ok(())
    };
    let unregister = |key: Shortcut| {
        registered.borrow_mut().retain(|id| *id != key.id());
        Ok(())
    };
    assert!(switch_bindings(&[old], &[first, collision], &register, &unregister).is_err());
    assert_eq!(*registered.borrow(), vec![old.id()]);
}
#[test]
fn contextual_binding_release_failure_restores_old_keys() {
    use std::cell::RefCell;
    let a = Shortcut::from_str("Control+KeyA").unwrap();
    let b = Shortcut::from_str("Control+KeyB").unwrap();
    let next = Shortcut::from_str("Control+KeyC").unwrap();
    let registered = RefCell::new(vec![a.id(), b.id()]);
    let register = |key: Shortcut| {
        registered.borrow_mut().push(key.id());
        Ok(())
    };
    let unregister = |key: Shortcut| {
        if key.id() == b.id() {
            return Err("release failed".into());
        }
        registered.borrow_mut().retain(|id| *id != key.id());
        Ok(())
    };
    assert!(switch_bindings(&[a, b], &[next], &register, &unregister).is_err());
    let mut actual = registered.into_inner();
    actual.sort();
    let mut expected = vec![a.id(), b.id()];
    expected.sort();
    assert_eq!(actual, expected);
}
#[test]
fn meter_requires_current_identity_sequence_and_finite_scalars() {
    let key = DictationKey {
        session_id: "fixture".into(),
        generation: 1,
        revision_id: 1,
    };
    let mut meter = CaptureMeter {
        session: key.clone(),
        level: 0.5,
        peak: 0.7,
        clipping: false,
        elapsed_ms: 500.0,
        sample_timestamp_ms: 500.0,
        sequence: 2.0,
    };
    assert!(valid_meter(
        &meter,
        &DictationPhase::Recording,
        Some(&key),
        1.0
    ));
    assert!(!valid_meter(
        &meter,
        &DictationPhase::Recording,
        Some(&key),
        2.0
    ));
    assert!(!valid_meter(
        &meter,
        &DictationPhase::Cancelled,
        Some(&key),
        1.0
    ));
    meter.session.revision_id += 1;
    assert!(!valid_meter(
        &meter,
        &DictationPhase::Recording,
        Some(&key),
        1.0
    ));
    meter.session = key.clone();
    meter.level = f32::NAN;
    assert!(!valid_meter(
        &meter,
        &DictationPhase::Recording,
        Some(&key),
        1.0
    ));
}
#[test]
fn loading_model_menu_cancels_instead_of_starting_again() {
    assert!(matches!(
        menu_action(&DictationPhase::LoadingModel),
        Some(ShellAction::Cancel)
    ));
}
#[test]
fn privacy_fence_rejects_late_same_generation_snapshots() {
    assert!(!accept_snapshot((4, 100), (4, 2), 5));
    assert!(accept_snapshot((5, 101), (4, 2), 5));
    assert!(!accept_snapshot((5, 100), (5, 101), 5));
}
#[test]
fn queued_idle_snapshot_cannot_release_pending_hold_ownership() {
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    keys.event(true, &DictationPhase::Idle);
    keys.observe(&DictationPhase::Idle);
    keys.observe(&DictationPhase::RequestingPermission);
    assert!(matches!(
        keys.event(false, &DictationPhase::RequestingPermission),
        Some(ShellAction::Stop)
    ));
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    keys.event(true, &DictationPhase::Idle);
    keys.observe(&DictationPhase::Idle);
    keys.observe(&DictationPhase::Recording);
    assert!(matches!(
        keys.event(false, &DictationPhase::Recording),
        Some(ShellAction::Stop)
    ));
}
#[test]
fn terminal_snapshot_clears_observed_hold_session() {
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    keys.event(true, &DictationPhase::Idle);
    keys.observe(&DictationPhase::Recording);
    keys.observe(&DictationPhase::Failed);
    assert!(keys.event(false, &DictationPhase::Failed).is_none());
}
#[test]
fn hold_release_never_discards_whatever_phase_the_start_has_reached() {
    // A quick or early release (start snapshot not arrived, permission,
    // model load, arming) asks to stop; the runtime defers it until audio
    // exists. It must never become Cancel: that would throw the dictation away.
    for phase in PHASES {
        let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
        assert!(matches!(
            keys.event(true, &DictationPhase::Idle),
            Some(ShellAction::Start)
        ));
        assert!(
            matches!(keys.event(false, &phase), Some(ShellAction::Stop)),
            "release in {phase:?}"
        );
    }
}
#[test]
fn hold_is_repeat_safe_and_releases_during_arm() {
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    assert!(matches!(
        keys.event(true, &DictationPhase::Idle),
        Some(ShellAction::Start)
    ));
    assert!(keys.event(true, &DictationPhase::Arming).is_none());
    assert!(matches!(
        keys.event(false, &DictationPhase::Arming),
        Some(ShellAction::Stop)
    ));
    assert!(keys.event(false, &DictationPhase::Idle).is_none());
}
#[test]
fn toggle_repeats_do_not_stop_and_release_does_not_stop() {
    let mut keys = KeyReducer::new(ShortcutBehavior::Toggle);
    assert!(matches!(
        keys.event(true, &DictationPhase::Idle),
        Some(ShellAction::Start)
    ));
    assert!(keys.event(true, &DictationPhase::Recording).is_none());
    assert!(keys.event(false, &DictationPhase::Recording).is_none());
    assert!(matches!(
        keys.event(true, &DictationPhase::Recording),
        Some(ShellAction::Stop)
    ));
    // A second press during a slow start stops (deferred), never cancels;
    // an impatient press while transcribing does not discard the result.
    keys.event(false, &DictationPhase::Recording);
    assert!(matches!(
        keys.event(true, &DictationPhase::LoadingModel),
        Some(ShellAction::Stop)
    ));
    keys.event(false, &DictationPhase::LoadingModel);
    assert!(keys.event(true, &DictationPhase::Transcribing).is_none());
}
#[test]
fn held_key_does_not_take_over_mouse_started_recording() {
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    assert!(keys.event(true, &DictationPhase::Recording).is_none());
    assert!(keys.event(false, &DictationPhase::Recording).is_none());
}
#[test]
fn privacy_reset_prevents_late_keyup_action() {
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    keys.event(true, &DictationPhase::Idle);
    keys.reset();
    assert!(keys.event(false, &DictationPhase::Recording).is_none());
}
#[test]
fn a_parked_draft_never_blocks_the_shortcut() {
    // Functional by default: a press starts the next dictation.
    // The runtime keeps the replaced draft (`Runtime::copy_last_transcript`).
    for behavior in [ShortcutBehavior::Hold, ShortcutBehavior::Toggle] {
        let mut keys = KeyReducer::new(behavior);
        assert!(matches!(
            keys.event(true, &DictationPhase::Ready),
            Some(ShellAction::Start)
        ));
    }
    // The tray item still opens the parked draft for review instead.
    assert!(menu_action(&DictationPhase::Ready).is_none());
}
#[test]
fn conflicting_bindings_are_rejected() {
    let mut prefs = Preferences::default();
    assert!(parse_dictation(&prefs).is_ok());
    prefs.cancel_shortcut = prefs.dictation_shortcut.clone();
    assert!(parse_cancel(&prefs).is_err());
    prefs.dictation_shortcut = "Space".into();
    assert!(parse_dictation(&prefs).is_err());
}
#[test]
fn login_is_opt_in_and_unavailable_service_does_not_block_other_preferences() {
    assert!(!should_change_login(
        true,
        false,
        false,
        LoginItemStatus::Unavailable
    ));
    assert!(!should_change_login(
        false,
        false,
        false,
        LoginItemStatus::Enabled
    ));
    assert!(should_change_login(
        true,
        false,
        true,
        LoginItemStatus::NotRegistered
    ));
    assert!(!should_change_login(
        false,
        true,
        true,
        LoginItemStatus::RequiresApproval
    ));
}
#[test]
fn requesting_permission_is_active_and_hold_release_does_not_cancel_it() {
    assert!(active(&DictationPhase::RequestingPermission));
    let mut keys = KeyReducer::new(ShortcutBehavior::Hold);
    keys.event(true, &DictationPhase::Idle);
    assert!(matches!(
        keys.event(false, &DictationPhase::RequestingPermission),
        Some(ShellAction::Stop)
    ));
}
#[test]
fn mode_entries_reject_every_pairwise_normalized_collision_before_rebind() {
    fn set(p: &mut Preferences, i: usize, value: &str) {
        match i {
            0 => p.dictation_shortcut = value.into(),
            1 => p.cancel_shortcut = value.into(),
            2 => p.contextual_shortcut = Some(value.into()),
            3 => p.plain_shortcut = Some(value.into()),
            _ => p.prompt_shortcut = Some(value.into()),
        }
    }
    let defaults = parse_modes(&Preferences::default()).unwrap();
    assert!(defaults[0].is_none() && defaults[1].is_some());
    for i in 0..5 {
        for j in i + 1..5 {
            let mut p = Preferences::default();
            for (slot, value) in ["Alt+A", "Alt+B", "Alt+C", "Alt+D", "Alt+E"]
                .into_iter()
                .enumerate()
            {
                set(&mut p, slot, value);
            }
            set(&mut p, i, "Control+Shift+Space");
            set(&mut p, j, "Shift+Ctrl+Space");
            assert!(parse_modes(&p).is_err(), "pair {i}/{j}");
        }
    }
    let p = Preferences {
        dictation_shortcut: "Alt+Super".into(),
        plain_shortcut: Some("Alt+P".into()),
        prompt_shortcut: Some("Alt+J".into()),
        ..Default::default()
    };
    assert!(parse_modes(&p).is_ok());
}
#[test]
fn mode_hold_release_owns_only_its_entry_in_every_phase() {
    for owner in [
        EntryTrigger::Selected,
        EntryTrigger::Plain,
        EntryTrigger::Prompt,
    ] {
        for phase in PHASES {
            let mut keys = EntryReducer::new(ShortcutBehavior::Hold);
            assert!(keys.event(owner, true, &DictationPhase::Ready).is_some());
            for other in [
                EntryTrigger::Selected,
                EntryTrigger::Plain,
                EntryTrigger::Prompt,
            ] {
                if other == owner {
                    continue;
                }
                assert!(keys.event(other, true, &phase).is_none());
                assert!(keys.event(other, false, &phase).is_none());
            }
            assert!(keys.event(owner, true, &phase).is_none());
            assert!(matches!(
                keys.event(owner, false, &phase),
                Some(ShellAction::HeldStop(_))
            ));
            assert!(keys.event(owner, false, &phase).is_none());
        }
    }
}
#[test]
fn mode_toggle_routes_start_preserves_repeat_and_does_not_cancel_transcription() {
    let mut keys = EntryReducer::new(ShortcutBehavior::Toggle);
    assert!(matches!(
        keys.event(EntryTrigger::Prompt, true, &DictationPhase::Idle),
        Some(ShellAction::ModeStart(
            jargon_domain::session_entry::ModeEntry::Prompt
        ))
    ));
    assert!(keys
        .event(EntryTrigger::Prompt, true, &DictationPhase::Recording)
        .is_none());
    assert!(keys
        .event(EntryTrigger::Plain, false, &DictationPhase::Recording)
        .is_none());
    assert!(keys
        .event(EntryTrigger::Prompt, false, &DictationPhase::Recording)
        .is_none());
    assert!(matches!(
        keys.event(EntryTrigger::Prompt, true, &DictationPhase::LoadingModel),
        Some(ShellAction::Stop)
    ));
    keys.event(EntryTrigger::Prompt, false, &DictationPhase::Transcribing);
    assert!(keys
        .event(EntryTrigger::Plain, true, &DictationPhase::Transcribing)
        .is_none());
    keys.reset();
    assert!(keys
        .event(EntryTrigger::Plain, false, &DictationPhase::Recording)
        .is_none());
}
#[test]
fn command_key_ends_like_the_other_keys() {
    // Hold: press starts a bound contextual session, release stops it.
    let mut keys = EntryReducer::new(ShortcutBehavior::Hold);
    let cycle = match keys.event(EntryTrigger::Command, true, &DictationPhase::Idle) {
        Some(ShellAction::HeldContextualStart(cycle)) => cycle,
        other => panic!("expected a held contextual start, got {other:?}"),
    };
    keys.observe(&DictationPhase::Recording);
    assert!(matches!(
        keys.event(EntryTrigger::Command, false, &DictationPhase::Recording),
        Some(ShellAction::HeldStop(stopped)) if stopped == cycle
    ));
    // Toggle: press starts, the next press stops, releases do nothing.
    let mut keys = EntryReducer::new(ShortcutBehavior::Toggle);
    assert!(matches!(
        keys.event(EntryTrigger::Command, true, &DictationPhase::Idle),
        Some(ShellAction::ContextualStart)
    ));
    assert!(keys
        .event(EntryTrigger::Command, false, &DictationPhase::Recording)
        .is_none());
    assert!(matches!(
        keys.event(EntryTrigger::Command, true, &DictationPhase::Recording),
        Some(ShellAction::Stop)
    ));
    // Escape clears a held Command press so its repeat cannot restart it.
    let mut keys = EntryReducer::new(ShortcutBehavior::Hold);
    keys.event(EntryTrigger::Command, true, &DictationPhase::Idle);
    keys.cancel();
    assert!(keys
        .event(EntryTrigger::Command, true, &DictationPhase::Cancelled)
        .is_none());
    assert!(keys
        .event(EntryTrigger::Command, false, &DictationPhase::Cancelled)
        .is_none());
}
#[test]
fn cancellation_suppresses_held_key_repeat_until_release() {
    let mut keys = EntryReducer::new(ShortcutBehavior::Hold);
    keys.event(EntryTrigger::Prompt, true, &DictationPhase::Idle);
    keys.cancel();
    assert!(keys
        .event(EntryTrigger::Prompt, true, &DictationPhase::Cancelled)
        .is_none());
    assert!(keys
        .event(EntryTrigger::Prompt, false, &DictationPhase::Cancelled)
        .is_none());
    assert!(matches!(
        keys.event(EntryTrigger::Plain, true, &DictationPhase::Cancelled),
        Some(ShellAction::HeldStart {
            entry: Some(jargon_domain::session_entry::ModeEntry::Plain),
            ..
        })
    ));
}
#[test]
fn four_binding_registration_failure_restores_original_set() {
    use std::cell::RefCell;
    let old = ["Alt+A", "Alt+B", "Alt+C", "Alt+D"].map(|s| Shortcut::from_str(s).unwrap());
    let new = ["Alt+A", "Alt+E", "Alt+F", "Alt+G"].map(|s| Shortcut::from_str(s).unwrap());
    let live = RefCell::new(
        old.iter()
            .map(Shortcut::id)
            .collect::<std::collections::BTreeSet<_>>(),
    );
    let result = switch_bindings(
        &old,
        &new,
        &|key| {
            if key.id() == new[3].id() {
                return Err("registration refused".into());
            }
            live.borrow_mut().insert(key.id());
            Ok(())
        },
        &|key| {
            live.borrow_mut().remove(&key.id());
            Ok(())
        },
    );
    assert!(result.is_err());
    assert_eq!(*live.borrow(), old.iter().map(Shortcut::id).collect());
}
#[test]
fn a_meter_burst_wakes_the_worker_once_and_it_reads_only_the_newest() {
    let slot = Latest::new();
    let wakes = (1..=1000).filter(|level| slot.put(*level)).count();
    assert_eq!(wakes, 1, "only the put into an empty slot queues a wake-up");
    assert_eq!(slot.take(), Some(1000));
    assert_eq!(slot.take(), None);
    // Once the worker has taken the value, the next meter wakes it again.
    assert!(slot.put(1001));
}
#[test]
fn a_meter_slot_shared_across_threads_never_goes_back_and_ends_on_the_newest() {
    let slot = Arc::new(Latest::new());
    let (wake, woken) = mpsc::channel();
    let producer = {
        let slot = Arc::clone(&slot);
        std::thread::spawn(move || {
            for level in 1..=10_000u32 {
                if slot.put(level) {
                    let _ = wake.send(());
                }
            }
        })
    };
    let mut seen = Vec::new();
    // Each wake-up stands for one put into an empty slot; the reader drains it.
    while woken.recv().is_ok() {
        if let Some(level) = slot.take() {
            seen.push(level);
        }
    }
    producer.join().unwrap();
    if let Some(level) = slot.take() {
        seen.push(level);
    }
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(seen.last(), Some(&10_000));
}
