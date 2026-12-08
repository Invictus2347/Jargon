//! Device and speech orchestration. The renderer never receives PCM or file authority.
pub(crate) mod anthropic;
mod api_connections;
mod authority;
pub(crate) mod auto_prompt;
pub(crate) mod bundled;
pub(crate) mod command_vision;
pub(crate) mod composition;
mod context_source;
pub(crate) mod contextual;
pub(crate) mod diagnostics;
pub(crate) mod direct;
pub(crate) mod history;
pub(crate) mod insertion;
pub(crate) mod invocation;
pub(crate) mod local_runtimes;
pub(crate) mod meaning;
pub(crate) mod model_availability;
pub(crate) mod ocr;
pub(crate) mod personalization;
pub(crate) mod phrases;
pub(crate) mod preparation;
pub(crate) mod profiles;
pub(crate) mod recognition;
mod remote;
pub(crate) mod reply;
pub(crate) mod route_persist;
pub(crate) mod router;
pub(crate) mod screenshot;
pub(crate) mod selection;
mod session;
pub(crate) mod setup;
pub(crate) mod window_context;
use authority::Authority;
pub(crate) use authority::RuntimeReservation;
use jargon_capture::{CaptureStatus, Recorder};
use jargon_domain::dictation::*;
use jargon_mappings::{MappingRepository, ResolveOptions};
use jargon_speech::{CancellationToken, SpeechService};
use serde::{Deserialize, Serialize};
use setup::ContextStatus;
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};

#[derive(Clone)]
pub struct Runtime {
    authority: Arc<authority::AuthorityLock>,
    model_permissions: Arc<Mutex<model_availability::PermissionObservation>>,
    recorder: Arc<Recorder>,
    speech: SpeechService,
    insertion: jargon_insertion::InsertionBroker,
    local_endpoint: Arc<jargon_local_endpoint::LocalEndpointService>,
    bundled: jargon_bundled_rewrite::BundledRewriteService,
    /// Term-matching models; the selection itself is the `meaning_model_id` preference.
    meaning: jargon_bundled_rewrite::MeaningService,
    rewrite_route: Arc<std::sync::atomic::AtomicU8>,
    direct: Arc<Mutex<direct::DirectHost>>,
    anthropic: Arc<Mutex<anthropic::AnthropicHost>>,
    chatgpt: Arc<crate::chatgpt::ChatgptState>,
    router: Arc<Mutex<router::RouterHost>>,
    inference_gate: jargon_bundled_rewrite::SharedInferenceGate,
    speech_lease: Arc<Mutex<Option<jargon_bundled_rewrite::InferenceLease>>>,
    /// Signalled whenever `workers` drops, so waiters need not poll.
    settled: Arc<Condvar>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    id: String,
    name: String,
    is_default: bool,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelCommand {
    Status {},
    Download { id: String },
    Import { id: String },
    Select { id: String },
    Remove { id: String },
    Load {},
    Unload {},
    Cancel {},
}
impl Runtime {
    pub fn new(
        root: std::path::PathBuf,
        chatgpt: Arc<crate::chatgpt::ChatgptState>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let rewriting = root.join("rewriting");
        Self::with_rewrite_root(root, rewriting, chatgpt)
    }
    fn with_rewrite_root(
        root: std::path::PathBuf,
        rewriting: std::path::PathBuf,
        chatgpt: Arc<crate::chatgpt::ChatgptState>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let inference_gate = jargon_bundled_rewrite::SharedInferenceGate::new();
        let bundled =
            jargon_bundled_rewrite::BundledRewriteService::new(rewriting, inference_gate.clone())?;
        let bundled_selected = bundled.snapshot()?.selected_model_id.is_some();
        let meaning = jargon_bundled_rewrite::MeaningService::new(root.join("meaning"))?;
        Ok(Self {
            bundled,
            meaning,
            model_permissions: Arc::new(Mutex::new(
                model_availability::PermissionObservation::default(),
            )),
            rewrite_route: Arc::new(std::sync::atomic::AtomicU8::new(u8::from(bundled_selected))),
            direct: Arc::new(Mutex::new(direct::DirectHost::default())),
            anthropic: Arc::new(Mutex::new(anthropic::AnthropicHost::default())),
            chatgpt,
            router: Arc::new(Mutex::new(router::RouterHost::default())),
            inference_gate,
            speech_lease: Arc::new(Mutex::new(None)),
            settled: Arc::new(Condvar::new()),
            authority: Arc::new(authority::AuthorityLock::new()),
            recorder: Arc::new(Recorder::new()?),
            speech: SpeechService::new(root)?,
            insertion: jargon_insertion::InsertionBroker::default(),
            local_endpoint: Arc::new(jargon_local_endpoint::LocalEndpointService::new()?),
        })
    }
    /// Copies the draft that the latest recording replaced. A new press never
    /// waits on a parked draft, so this is how that draft stays retrievable.
    pub(crate) fn copy_last_transcript(&self) -> Result<(), DictationFault> {
        let text = self
            .authority()
            .ok()
            .and_then(|a| a.last_transcript.as_ref().map(|(text, _)| text.clone()))
            .ok_or_else(|| fault("no_transcript", "There is no earlier transcript to copy."))?;
        copy_text(&text)
    }
    pub(crate) fn snapshot(&self) -> Result<DictationSnapshot, String> {
        Ok(self.authority()?.coordinator.snapshot())
    }
    pub(crate) fn report_error(&self, app: &tauri::AppHandle, message: &str) {
        self.report_fault(app, fault("controls", message));
    }
    /// Keeps the fault code, so the UI can offer the specific fix (Command gates).
    pub(crate) fn report_fault(&self, app: &tauri::AppHandle, failure: DictationFault) {
        if let Ok(mut authority) = self.authority() {
            authority.coordinator.report_error(failure);
        }
        self.publish(app);
    }
    fn publish(&self, app: &tauri::AppHandle) {
        if let Ok(snapshot) = self.snapshot() {
            if let Some(state) = app.try_state::<diagnostics::DiagnosticsState>() {
                if let Ok(mut store) = state.0.lock() {
                    store.bind_generation(snapshot.generation);
                }
            }
            let _ = app.emit_to("main", "dictation-snapshot-v2", &snapshot);
            if let Some(key) = &snapshot.session {
                self.publish_invocation(app, key);
            }
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.update(&snapshot);
            }
        }
        self.publish_output(app);
        self.publish_composition(app);
        self.publish_context::<jargon_insertion::selection_context::SelectionKind>(app);
        self.publish_context::<jargon_insertion::window_context::WindowKind>(app);
    }
    /// `rewarm`: the purge is not a sleep, a lock or an exit (a display change, say), so the
    /// device stays in use and the speech model is loaded again right after it is released,
    /// instead of leaving the next press to pay a cold load.
    pub fn purge(&self, app: &tauri::AppHandle, rewarm: bool) {
        self.insertion.purge();
        let _ = self.cancel_direct_authority();
        let _ = self.cancel_anthropic_authority();
        let _ = self.cancel_router_authority();
        let _ = self.bundled.cancel_current();
        let mut worker = None;
        if let Ok(mut a) = self.authority() {
            if let Ok(snapshot) = self.local_endpoint.disconnect() {
                let _ = app.emit_to("main", "local-connection-v1", snapshot);
            }
            a.cancellation.cancel();
            a.model_cancellation.cancel();
            a.retry = None;
            a.recognition = None;
            a.audio_deadline = None;
            a.mappings = None;
            a.mapping_result = None;
            a.code_phrase = None;
            a.cleanup = None;
            a.output.clear();
            a.composition.clear();
            a.invalidate_screenshot();
            a.invalidate_reply();
            a.selection.clear();
            a.window.clear();
            a.invocation.revoke();
            a.preparation.clear();
            a.contextual.clear();
            a.entry.clear();
            if let Some(state) = app.try_state::<diagnostics::DiagnosticsState>() {
                if let Ok(mut store) = state.0.lock() {
                    let _ = store.clear();
                }
            }
            a.image.clear();
            a.ocr.clear();
            a.reply.clear();
            a.last_transcript = None;
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.set_last_transcript(false);
            }
            let _ = a.coordinator.dismiss();
            worker = Some(self.hold(&mut a));
        }
        self.publish(app);
        // The route outlives a purge: a sign-in or key still answers after the window closes
        // or the screen locks, so say what is true now, not that nothing can rewrite. Only
        // the local server above was disconnected, and its route reports that itself.
        self.publish_bundled(app);
        let rt = self.clone();
        std::thread::spawn(move || {
            let worker = worker;
            let _ = rt.recorder.cancel();
            let _ = rt.unload_speech();
            let _ = rt.bundled.unload();
            // Release the worker first: a press during the reload waits for the model like
            // any other load, rather than being told the runtime is busy.
            drop(worker);
            if rewarm {
                rt.warm_speech();
            }
        });
    }
    fn expire_session(&self) -> bool {
        let expired = if let Ok(mut a) = self.authority() {
            if a.coordinator.expire() {
                a.image.clear();
                a.ocr.clear();
                a.reply.clear();
                a.recognition = None;
                a.mappings = None;
                a.mapping_result = None;
                a.code_phrase = None;
                a.cleanup = None;
                a.output.clear();
                a.composition.clear();
                a.invalidate_screenshot();
                a.invalidate_reply();
                a.selection.clear();
                a.window.clear();
                a.invocation.revoke();
                a.preparation.clear();
                a.contextual.clear();
                a.entry.clear();
                Some(self.hold(&mut a))
            } else {
                None
            }
        } else {
            None
        };
        if expired.is_some() {
            // Broker recovery callbacks may acquire authority: never purge while
            // holding it. The worker reservation prevents a new session here.
            self.insertion.purge();
        }
        expired.is_some()
    }
    pub(crate) fn maintain_history(&self, app: &tauri::AppHandle) -> Result<(), String> {
        let generation = self.snapshot()?.generation;
        self.commit_maintenance(generation, || {
            let settings = app.state::<crate::settings::SettingsState>().snapshot()?;
            if !settings.persistent || settings.error.is_some() {
                return Err("Encrypted settings are unavailable for history maintenance.".into());
            }
            let status = app
                .state::<crate::history::HistoryState>()
                .maintain(history::policy_from_preferences(&settings.preferences)?)?;
            let _ = app.emit_to("main", "history-status-v1", status);
            Ok(())
        })
    }
    pub fn monitor(&self, app: tauri::AppHandle) {
        let rt = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(40));
            let expired = rt.expire_session();
            let meter = rt.recorder.snapshot();
            let mut auto_stop = None;
            let mut publish = expired;
            if let Ok(mut a) = rt.authority() {
                // A replaced draft is kept no longer than a parked one would be.
                if a.last_transcript.as_ref().is_some_and(|(_, kept)| {
                    kept.elapsed().as_secs_f64() * 1000.0 >= TRANSCRIPT_TTL_MS
                }) {
                    a.last_transcript = None;
                    if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                        shell.set_last_transcript(false);
                    }
                }
                if a.retry
                    .as_ref()
                    .is_some_and(|r| Instant::now() >= r.expires)
                {
                    a.retry = None;
                    a.recognition = None;
                    a.coordinator.set_retry_available(false);
                    publish = true;
                }
                if a.audio_deadline
                    .as_ref()
                    .is_some_and(|(_, until)| Instant::now() >= *until)
                {
                    if let Some((key, _)) = a.audio_deadline.take() {
                        a.cancellation.cancel();
                        a.retry = None;
                        a.recognition = None;
                        publish |= a.coordinator.fail(
                            &key,
                            fault(
                                "retry_expired",
                                "The recording has expired. Start a new recording.",
                            ),
                        );
                        a.coordinator.set_retry_available(false);
                    }
                }
                let snapshot = a.coordinator.snapshot();
                if snapshot.phase == DictationPhase::Recording {
                    if let Some(key) = snapshot.session {
                        let reading = CaptureMeter {
                            session: key.clone(),
                            level: meter.level,
                            peak: meter.peak,
                            clipping: meter.clipping,
                            elapsed_ms: meter.elapsed_ms as f64,
                            sample_timestamp_ms: meter.sample_timestamp_ms as f64,
                            sequence: meter.sequence as f64,
                        };
                        let _ = app.emit_to("main", "capture-meter-v2", &reading);
                        if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                            shell.update_meter(&reading);
                        }
                        match meter.status {
                            CaptureStatus::LimitReached => auto_stop = Some(key),
                            CaptureStatus::Failed => {
                                a.cancellation.cancel();
                                publish |= a.coordinator.fail(
                                    &key,
                                    fault(
                                        "capture_failed",
                                        &rt.recorder
                                            .last_error()
                                            .map(|e| e.to_string())
                                            .unwrap_or_else(|| {
                                                "The microphone stopped. Try another input device."
                                                    .into()
                                            }),
                                    ),
                                );
                            }
                            _ => {}
                        }
                    }
                }
            }
            if publish {
                rt.publish(&app);
            }
            if let Some(session) = auto_stop {
                let _ = rt.dispatch(&app, DictationCommand::Stop { session });
            }
        });
    }
}
fn copy_text(text: &str) -> Result<(), DictationFault> {
    let mut child = Command::new("/usr/bin/pbcopy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| fault("clipboard", "Could not open the clipboard."))?;
    child
        .stdin
        .take()
        .ok_or_else(|| fault("clipboard", "Clipboard unavailable."))?
        .write_all(text.as_bytes())
        .map_err(|_| fault("clipboard", "Could not copy the text."))?;
    if child
        .wait()
        .map_err(|_| fault("clipboard", "Could not finish copying."))?
        .success()
    {
        Ok(())
    } else {
        Err(fault("clipboard", "Could not copy the text."))
    }
}
/// Runs off the main thread: a Start pressed while short background work is finishing
/// (the microphone list refreshing after the last session, say) then waits for it,
/// as a hotkey press does, instead of being refused as "busy".
#[tauri::command]
pub async fn dictation_ipc(
    app: tauri::AppHandle,
    state: tauri::State<'_, Runtime>,
    payload: String,
) -> Result<DictationReply, String> {
    let rt = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = decode(&payload).and_then(|command| {
            if let DictationCommand::CopyOriginal { session } = command {
                let (text, snapshot) = {
                    let a = rt.authority()?;
                    (
                        a.coordinator.text(&session, true)?,
                        a.coordinator.snapshot(),
                    )
                };
                copy_text(&text)?;
                Ok(snapshot)
            } else {
                rt.dispatch(&app, command)
            }
        });
        match result {
            Ok(snapshot) => DictationReply::Accepted { snapshot },
            Err(error) => DictationReply::Rejected { error },
        }
    })
    .await
    .map_err(|_| "The dictation command did not finish.".to_string())
}
#[tauri::command]
pub async fn input_devices(state: tauri::State<'_, Runtime>) -> Result<Vec<Device>, String> {
    let rt = state.inner().clone();
    let worker = {
        let mut a = rt.authority()?;
        if a.workers > 0 || a.coordinator.is_busy() {
            return Err("Microphone discovery is unavailable during an active operation.".into());
        }
        rt.hold(&mut a)
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _worker = worker;
        rt.recorder
            .list_devices()
            .map(|ds| {
                ds.into_iter()
                    .map(|d| Device {
                        id: d.id,
                        name: d.name,
                        is_default: d.is_default,
                    })
                    .collect()
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "Device discovery failed.".to_string())?
}
#[tauri::command]
pub async fn speech_ipc(
    app: tauri::AppHandle,
    state: tauri::State<'_, Runtime>,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: ModelCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        4096,
        "Model request is too large.",
        "Unsupported model request.",
    )?;
    let rt = state.inner().clone();
    let pending = match command {
        ModelCommand::Status {} => {
            return tauri::async_runtime::spawn_blocking(move || speech_status(&rt))
                .await
                .map_err(|_| "Model status unavailable.")?;
        }
        ModelCommand::Cancel {} => {
            rt.authority()?.model_cancellation.cancel();
            return Ok(serde_json::json!({"accepted": true}));
        }
        ModelCommand::Import { id } => PendingJob::PickArchive(id),
        ModelCommand::Download { id } => PendingJob::Ready(ModelJob::Download { id }),
        ModelCommand::Select { id } => PendingJob::Ready(ModelJob::Select { id }),
        ModelCommand::Remove { id } => PendingJob::Ready(ModelJob::Remove { id }),
        ModelCommand::Load {} => PendingJob::Ready(ModelJob::Load),
        ModelCommand::Unload {} => PendingJob::Ready(ModelJob::Unload),
    };
    let (model, cancel) = {
        let mut a = rt.authority()?;
        if a.workers > 0 || a.coordinator.is_busy() {
            return Err("Finish or cancel the active operation first.".into());
        }
        if a.retry.is_some() {
            return Err(
                "Retry or discard the retained recording before changing speech models.".into(),
            );
        }
        let cancel = CancellationToken::new();
        a.model_cancellation = cancel.clone();
        (rt.hold_model(&mut a), cancel)
    };
    let job = match pending {
        PendingJob::Ready(job) => job,
        // A native picker grants access to one archive; renderer paths are never accepted.
        PendingJob::PickArchive(id) => match picked_archive(&app).await? {
            Some(archive) => ModelJob::Import { id, archive },
            None => return Ok(serde_json::json!({"cancelled": true})),
        },
    };
    let handle = app.clone();
    std::thread::spawn(move || {
        let progress = |p| {
            let _ = handle.emit_to("main", "model-progress-v1", p);
        };
        let result = rt.run_model_job(job, &cancel, progress);
        drop(model);
        let reply = match result {
            Ok(()) => serde_json::json!({"ok": true}),
            Err(e) => serde_json::json!({"ok": false, "code": e.code(), "message": e.to_string()}),
        };
        let _ = handle.emit_to("main", "model-result-v1", reply);
    });
    Ok(serde_json::json!({"accepted": true}))
}

fn speech_status(rt: &Runtime) -> Result<serde_json::Value, String> {
    let status = rt.speech.status().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "status": status,
        "catalog": rt.speech.catalog(),
        "busy": rt.authority().map(|a| a.model_busy).unwrap_or(true),
    }))
}

/// A speech-model job that runs on its own thread. An import carries the
/// archive the native picker granted.
enum ModelJob {
    Import {
        id: String,
        archive: std::path::PathBuf,
    },
    Download {
        id: String,
    },
    Select {
        id: String,
    },
    Remove {
        id: String,
    },
    Load,
    Unload,
}

/// A model job ready to run, or an import still waiting for its archive.
enum PendingJob {
    Ready(ModelJob),
    PickArchive(String),
}

impl Runtime {
    fn run_model_job(
        &self,
        job: ModelJob,
        cancel: &CancellationToken,
        progress: impl Fn(jargon_speech::InstallProgress),
    ) -> jargon_speech::Result<()> {
        // A finished download/import is selected and warmed so dictation uses it at once.
        let select_and_load = |id: &str| {
            self.speech
                .select(id)
                .and_then(|()| self.load_speech(cancel))
        };
        match job {
            ModelJob::Import { id, archive } => self
                .speech
                .import_archive(&id, archive, cancel, progress)
                .and_then(|()| select_and_load(&id)),
            ModelJob::Download { id } => self
                .speech
                .install_download(&id, cancel, progress)
                .and_then(|()| select_and_load(&id)),
            ModelJob::Select { id } => select_and_load(&id),
            ModelJob::Remove { id } => self.speech.remove(&id),
            ModelJob::Load => self.load_speech(cancel),
            ModelJob::Unload => self.unload_speech(),
        }
    }
}

/// Shows the native archive picker on the main thread; None when it was
/// cancelled.
async fn picked_archive(app: &tauri::AppHandle) -> Result<Option<std::path::PathBuf>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    if app
        .run_on_main_thread(move || {
            let _ = tx.send(pick_archive());
        })
        .is_err()
    {
        return Err("Could not open the file picker.".into());
    }
    match tauri::async_runtime::spawn_blocking(move || rx.recv()).await {
        Ok(Ok(Some(path))) => Ok(Some(path)),
        _ => Ok(None),
    }
}
#[cfg(target_os = "macos")]
fn pick_archive() -> Option<std::path::PathBuf> {
    jargon_domain::native::pick_archive()
}
#[cfg(not(target_os = "macos"))]
fn pick_archive() -> Option<std::path::PathBuf> {
    None
}
