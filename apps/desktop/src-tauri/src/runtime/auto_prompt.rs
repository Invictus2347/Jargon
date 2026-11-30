//! Auto Prompt from the macOS Services menu ("Auto Prompt with Jargon").
//!
//! The selected text becomes the Original of a Ready `Selection` session bound
//! to the Prompt entry, so everything after the source is the existing Prompt
//! pipeline: personal mappings, the selected role preset, the configured
//! provider with its consent and auto-send gates, and the hotkey rewrite's
//! delivery (`composition::settle_rewrite_now`). Rust owns the session, the
//! provider call and insertion. The native Services handler (native/services.m)
//! only carries the pasteboard text in and the returned text out.
use super::*;
use jargon_domain::auto_prompt::{self as rules, Finish, Poll, Route, ServiceSlot};
use std::ffi::{c_char, CStr, CString};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
static SERVICE: Mutex<Option<ServiceSlot>> = Mutex::new(None);
static TICKETS: AtomicU64 = AtomicU64::new(1);

/// Registers the Services provider once the app is set up.
///
/// Must be called on the main thread: AppKit's `servicesProvider` may only be set there.
pub(crate) fn install(app: &tauri::AppHandle) {
    let _ = APP.set(app.clone());
    #[cfg(target_os = "macos")]
    assert!(
        jargon_domain::native::is_main_thread(),
        "the Services provider is installed on the main thread"
    );
    // SAFETY: no arguments; registers the Services provider, on the main thread as asserted.
    #[cfg(target_os = "macos")]
    unsafe {
        extern "C" {
            fn jargon_services_install();
        }
        jargon_services_install();
    }
}

fn slot<T>(f: impl FnOnce(&mut Option<ServiceSlot>) -> T) -> T {
    let mut guard = SERVICE.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut guard)
}
/// The slot for this session, if a Services request owns it.
fn owned<T>(key: &DictationKey, f: impl FnOnce(&mut ServiceSlot) -> T) -> Option<T> {
    slot(|s| {
        s.as_mut()
            .filter(|s| s.owns(&key.session_id, key.generation))
            .map(f)
    })
}
fn pill(app: &tauri::AppHandle, delivery: crate::pill::Delivery) {
    if let Some(shell) = app.try_state::<crate::shell::Shell>() {
        shell.delivered(delivery);
    }
}

impl Runtime {
    /// Starts the Prompt pipeline on selected text. Runs off the main thread.
    fn begin_auto_prompt(
        &self,
        app: &tauri::AppHandle,
        ticket: u64,
        text: String,
    ) -> Result<(), &'static str> {
        rules::admit(&text).map_err(|refusal| refusal.note())?;
        let settings = app.state::<crate::settings::SettingsState>();
        let mut preferences = settings
            .snapshot()
            .map_err(|_| "Auto Prompt failed. Nothing changed")?
            .preferences;
        jargon_domain::session_entry::ModeEntry::Prompt.apply_preferences(&mut preferences);
        if !app
            .try_state::<crate::shell::Shell>()
            .is_some_and(|shell| shell.status().jargon_available)
        {
            return Err(rules::failure_note(Some("not connected")));
        }
        let options = ResolveOptions {
            use_mappings: preferences.mappings_enabled,
            literal: false,
            protected_ranges: vec![],
        };
        // Personal mappings apply first, exactly as after recognition.
        let frozen = if options.use_mappings {
            Some(
                settings
                    .with_vault(|vault| {
                        MappingRepository::load(vault)
                            .and_then(|library| {
                                library.freeze(preferences.mapping_domain.as_deref())
                            })
                            .map_err(|e| e.to_string())
                    })
                    .map_err(|_| "Auto Prompt: mappings unavailable")?,
            )
        } else {
            None
        };
        let resolved = frozen
            .as_ref()
            .map(|library| library.resolve(&text, &options))
            .transpose()
            .map_err(|_| "Auto Prompt: mappings unavailable")?;
        let mapped = resolved.as_ref().map(|resolved| {
            (
                resolved.mapped_text.clone(),
                MappingSummary {
                    applied_count: resolved.applied.len() as u32,
                    version_ids: resolved
                        .applied
                        .iter()
                        .map(|m| m.version.version_id.clone())
                        .collect(),
                    requires_review: !resolved.can_auto_insert,
                    notice: (!resolved.conflicts.is_empty()).then(|| {
                        "A mapping is ambiguous. Your wording is preserved at the conflict.".into()
                    }),
                },
            )
        });
        let entry = Some(jargon_domain::session_entry::ModeEntry::Prompt);
        let key = {
            let mut a = self
                .authority()
                .map_err(|_| "Auto Prompt failed. Nothing changed")?;
            // A recording, transcription or rewrite in progress is never replaced.
            if a.coordinator.is_busy() || a.rewrite_in_flight() || a.workers > 0 {
                return Err("Jargon is busy. Try Auto Prompt again");
            }
            let replaced = a.keep_superseded_draft();
            let key = a
                .coordinator
                .begin_selected_text(uuid::Uuid::new_v4().to_string(), text, mapped)
                .map_err(|_| "Auto Prompt failed. Nothing changed")?;
            if replaced {
                if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                    shell.set_last_transcript(true);
                }
            }
            a.image.clear();
            a.ocr.clear();
            a.reply.clear();
            a.cancellation = CancellationToken::new();
            a.retry = None;
            a.recognition = None;
            a.code_phrase = None;
            a.cleanup = None;
            a.composition.clear();
            a.invalidate_screenshot();
            a.invalidate_reply();
            a.selection.clear();
            a.window.clear();
            a.invocation.revoke();
            a.preparation.clear();
            a.contextual.clear();
            a.mappings = frozen.map(Arc::new);
            a.mapping_result = resolved;
            a.mapping_options = options;
            a.mapping_domain = preferences.mapping_domain.clone();
            a.entry.clear();
            a.entry.bind(&key, entry);
            a.coordinator
                .set_mode_entry(&key, entry)
                .map_err(|_| "Auto Prompt failed. Nothing changed")?;
            // No paste target: the prompt only returns through the Services
            // reply, or stays in Jargon for Copy.
            a.output = insertion::OutputState::default();
            key
        };
        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
            shell.set_session_mode(key.generation, crate::pill::PillMode::Prompt);
            // Rule 7: the pill names the provider doing the rewrite.
            let route = self
                .rewrite_labels()
                .map(|(route, _)| route)
                .unwrap_or_else(|_| "text model".into());
            shell.set_contextual_label(
                Some(format!("Auto Prompt \u{b7} {route}")),
                Some(key.clone()),
            );
        }
        self.publish(app);
        slot(|s| {
            if let Some(s) = s.as_mut().filter(|s| s.ticket == ticket) {
                s.started(key.session_id.clone(), key.generation);
            }
        });
        self.begin_auto_rewrite(app, &key, false);
        if let Ok(mut a) = self.authority() {
            if let Some(auto) = a.composition.auto.as_mut().filter(|x| x.owns(&key)) {
                auto.auto_prompt = true;
            }
        }
        self.compose_after_recognition(app, &key);
        Ok(())
    }

    /// The rewrite settled for an Auto Prompt session. `rewritten` is false when
    /// no usable rewrite exists; `note` is the rewrite path's short reason.
    pub(super) fn settle_auto_prompt(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        rewritten: bool,
        note: Option<&'static str>,
    ) {
        let text = if rewritten {
            self.authority()
                .ok()
                .and_then(|a| a.coordinator.text(key, false).ok())
        } else {
            None
        };
        let route = match text {
            Some(text) => owned(key, |s| s.rewritten(text)).unwrap_or(Route::KeepInJargon),
            None => {
                let why = rules::failure_note(note);
                owned(key, |s| s.failed(why));
                Route::Nothing
            }
        };
        match route {
            // The Services handler writes it back; `finish` ends the session.
            Route::ReturnToHost => {}
            Route::KeepInJargon => self.keep_auto_prompt(app),
            Route::Nothing => {
                // Rule 3: the selection stays as it was; the pill says why.
                pill(
                    app,
                    crate::pill::Delivery::Failed(rules::failure_note(note)),
                );
                let _ = self.dispatch(app, DictationCommand::Dismiss {});
            }
        }
    }
    /// The rewrite waits in Jargon for the user's Send: release the host app.
    pub(super) fn park_auto_prompt(&self, app: &tauri::AppHandle, key: &DictationKey) {
        owned(key, ServiceSlot::parked);
        pill(app, crate::pill::Delivery::Notice(rules::WAITING_FOR_SEND));
    }
    /// The superseded or expired session will never settle.
    pub(super) fn drop_auto_prompt(&self, key: Option<&DictationKey>) {
        slot(|s| {
            if let Some(s) = s.as_mut() {
                if key.is_none_or(|key| s.owns(&key.session_id, key.generation)) {
                    s.failed(rules::failure_note(Some("superseded")));
                }
            }
        });
    }
    /// No Services request is waiting for this prompt any more. It is kept in
    /// Jargon's review, which has Copy (rule 2): never pasted later, because the
    /// host's field, tab or selection may have changed, and never put on the
    /// clipboard unless the user presses Copy.
    fn keep_auto_prompt(&self, app: &tauri::AppHandle) {
        pill(app, crate::pill::Delivery::Notice(rules::READY_TO_COPY));
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _ = crate::shell::open_settings(handle);
        });
    }
    /// The Services handler returned.
    fn finish_auto_prompt(&self, app: &tauri::AppHandle, ticket: u64, returned: bool) {
        let finished = slot(|s| {
            let slot = s.as_mut().filter(|s| s.ticket == ticket)?;
            let owner = slot
                .owner()
                .map(|(id, generation)| (id.to_string(), generation));
            Some((slot.finish(returned), owner))
        });
        let Some((finish, owner)) = finished else {
            return;
        };
        let key = owner.and_then(|(id, generation)| {
            self.authority().ok().and_then(|a| {
                a.coordinator
                    .snapshot()
                    .session
                    .filter(|k| k.session_id == id && k.generation == generation)
            })
        });
        match (finish, key) {
            (Finish::Returned, _) => {
                // macOS hands the text to the app that asked for it, which
                // declared it takes text back; Jargon cannot observe the edit.
                pill(
                    app,
                    crate::pill::Delivery::InsertedNote("returned to the app"),
                );
                let _ = self.dispatch(app, DictationCommand::Dismiss {});
            }
            (Finish::Keep(_), Some(_)) => self.keep_auto_prompt(app),
            _ => {}
        }
    }
}

// The native Services handler's interface. Every call returns quickly: the
// handler waits by polling while its run loop keeps Jargon responsive.

/// Starts Auto Prompt on `text`. `returns` is true for the entry whose handler
/// waits to return the prompt to the selection; false for the send-only Copy
/// entry, whose prompt is kept in Jargon. Returns a ticket (never 0), or 0 when
/// the request was refused before anything was sent; the pill says why.
///
/// # Safety
///
/// `text` is null or points at a NUL-terminated string that stays valid and
/// unmodified for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn jargon_auto_prompt_begin(text: *const c_char, returns: bool) -> u64 {
    let Some(app) = APP.get() else {
        return 0;
    };
    let text = if text.is_null() {
        String::new()
    } else {
        // SAFETY: non-null; the Services handler passes a NUL-terminated `UTF8String` that
        // stays alive for this call.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };
    if let Err(refusal) = rules::admit(&text) {
        pill(app, crate::pill::Delivery::Failed(refusal.note()));
        return 0;
    }
    let ticket = TICKETS.fetch_add(1, Ordering::Relaxed);
    let mut parked = false;
    let accepted = slot(|s| {
        // One at a time. A request whose session can no longer settle is stale.
        if let Some(current) = s.as_ref().filter(|s| s.active()) {
            let rt = app.state::<Runtime>();
            let live = current.owner().is_none()
                || rt.try_authority().is_none_or(|a| {
                    a.composition.auto.as_ref().is_some_and(|auto| {
                        current.owner().is_some_and(|(id, g)| auto.owns_id(id, g))
                    })
                });
            if live {
                parked = current.waiting_for_send();
                return false;
            }
        }
        *s = Some(if returns {
            ServiceSlot::new(ticket)
        } else {
            ServiceSlot::to_jargon(ticket)
        });
        true
    });
    if !accepted {
        pill(
            app,
            if parked {
                crate::pill::Delivery::Notice(rules::WAITING_FOR_SEND)
            } else {
                crate::pill::Delivery::Failed("Auto Prompt already running")
            },
        );
        return 0;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let rt = handle.state::<Runtime>();
        if let Err(why) = rt.begin_auto_prompt(&handle, ticket, text) {
            slot(|s| {
                if let Some(s) = s.as_mut().filter(|s| s.ticket == ticket) {
                    s.failed(why);
                }
            });
            pill(&handle, crate::pill::Delivery::Failed(why));
        }
    });
    ticket
}

/// 0 pending; 1 text to return (`out` set, free with `jargon_auto_prompt_free`);
/// 2 nothing to return (failed or refused); 3 waiting for Send in Jargon.
///
/// # Safety
///
/// `out` is null or points at a writable `char *` slot. A string written there
/// is owned by the caller and must be released with `jargon_auto_prompt_free`.
#[no_mangle]
pub unsafe extern "C" fn jargon_auto_prompt_poll(ticket: u64, out: *mut *mut c_char) -> i32 {
    let poll = slot(|s| match s.as_ref().filter(|s| s.ticket == ticket) {
        Some(s) => s.poll(),
        None => Poll::Nothing,
    });
    match poll {
        Poll::Pending => 0,
        Poll::Return(text) => match CString::new(text) {
            Ok(text) if !out.is_null() => {
                // SAFETY: `out` is non-null and points at the handler's `char *` slot; the
                // handler hands the string back to `jargon_auto_prompt_free`.
                unsafe { *out = text.into_raw() };
                1
            }
            _ => 2,
        },
        Poll::Nothing => 2,
        Poll::WaitingForSend => 3,
    }
}

/// The handler is returning. `returned` is true when the text was written to
/// the Services pasteboard. A result still on its way is kept in Jargon for Copy.
#[no_mangle]
pub extern "C" fn jargon_auto_prompt_finish(ticket: u64, returned: bool) {
    let Some(app) = APP.get() else {
        return;
    };
    let handle = app.clone();
    std::thread::spawn(move || {
        handle
            .state::<Runtime>()
            .finish_auto_prompt(&handle, ticket, returned);
    });
}

/// Releases a string returned by `jargon_auto_prompt_poll`.
///
/// # Safety
///
/// `text` is null or a pointer `jargon_auto_prompt_poll` returned that has not
/// been freed yet; it must not be used after this call.
#[no_mangle]
pub unsafe extern "C" fn jargon_auto_prompt_free(text: *mut c_char) {
    if !text.is_null() {
        // SAFETY: non-null `text` is a pointer `jargon_auto_prompt_poll` made with
        // `CString::into_raw`, freed here exactly once.
        drop(unsafe { CString::from_raw(text) });
    }
}
