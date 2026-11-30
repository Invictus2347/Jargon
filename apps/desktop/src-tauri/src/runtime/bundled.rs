//! Host-owned offline route and one shared heavy-inference lease.
use super::*;
use jargon_bundled_rewrite::HeavyKind;
use jargon_sync::CancellationToken as ComposeCancel;
use std::sync::atomic::Ordering;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum BundledCommand {
    Status {},
    Download { id: String },
    Import { id: String },
    Select { id: String },
    Remove { id: String },
    Load {},
    Unload {},
    Cancel {},
}
/// Bound on waiting for another speech-model operation; a load is itself
/// bounded at 60 seconds by `SpeechService::load_with_cancel`.
const SPEECH_LOAD_WAIT: Duration = Duration::from_secs(65);
/// Bound on waiting for a model operation that is already running (the launch
/// warm load, the reload after sleep or unlock) before a rewrite or a click on
/// Use reports that Jargon is busy.
const MODEL_SETTLE: Duration = Duration::from_secs(20);
/// The same wait for a change of provider, which holds the session meanwhile.
const ROUTE_SETTLE: Duration = Duration::from_secs(5);
/// Shown when a model operation outlasts those waits.
pub(super) const MODEL_BUSY: &str =
    "Jargon is still busy with another model. Wait a few seconds and try again.";

/// Retries `operation` while the on-device rewrite service reports another
/// operation in progress, until it settles or `deadline` passes.
fn settle_bundled<T>(
    deadline: Instant,
    mut operation: impl FnMut() -> jargon_bundled_rewrite::Result<T>,
) -> Result<T, String> {
    loop {
        match operation() {
            Err(jargon_bundled_rewrite::Error::Busy) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(jargon_bundled_rewrite::Error::Busy) => return Err(MODEL_BUSY.into()),
            other => return other.map_err(|e| e.to_string()),
        }
    }
}
/// Retries `operation` while the speech service reports another operation in
/// progress, until it settles, `cancel` fires or `deadline` passes.
pub(super) fn wait_while_busy(
    cancel: &CancellationToken,
    deadline: Instant,
    mut operation: impl FnMut() -> jargon_speech::Result<()>,
) -> jargon_speech::Result<()> {
    loop {
        match operation() {
            Err(jargon_speech::SpeechError::Busy)
                if !cancel.is_cancelled() && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            other => return other,
        }
    }
}
impl Runtime {
    /// Frees the speech model and loads the selected on-device rewrite model.
    /// Both share one inference lease, so a speech load already under way (the
    /// launch warm load, the reload after sleep or unlock) is waited out here
    /// instead of failing the rewrite or the click on Use as "busy".
    pub(super) async fn load_bundled_settled(&self, cancel: &ComposeCancel) -> Result<(), String> {
        use jargon_bundled_rewrite::Error;
        let deadline = Instant::now() + MODEL_SETTLE;
        loop {
            match self.unload_speech() {
                Err(jargon_speech::SpeechError::Busy) => {}
                Err(error) => return Err(error.to_string()),
                Ok(()) => match self.bundled.load(cancel.clone()).await {
                    Err(Error::Busy | Error::HeavyInferenceBusy) => {}
                    Err(error) => return Err(error.to_string()),
                    Ok(_) => return Ok(()),
                },
            }
            if cancel.is_cancelled() {
                return Err(Error::Cancelled.to_string());
            }
            if Instant::now() >= deadline {
                return Err(MODEL_BUSY.into());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    /// Hands the rewrite route to another provider: stops an on-device load in
    /// flight, frees the model and forgets the selection. A load that is still
    /// winding down is waited out; a download or an import is left running and
    /// reported as busy.
    pub(super) fn release_bundled(&self) -> Result<(), String> {
        let deadline = Instant::now() + ROUTE_SETTLE;
        let loading = self
            .bundled
            .snapshot()
            .ok()
            .and_then(|snapshot| snapshot.operation)
            .is_some_and(|operation| operation.phase == "loading");
        if loading {
            let _ = self.bundled.cancel_current();
        }
        settle_bundled(deadline, || self.bundled.unload())?;
        settle_bundled(deadline, || self.bundled.clear_selection())
    }
    /// Makes `id` the selected on-device model. A model still loaded from an
    /// earlier choice is freed first, so Use never fails as "in use".
    pub(super) fn select_bundled(&self, id: &str) -> Result<(), String> {
        let deadline = Instant::now() + ROUTE_SETTLE;
        settle_bundled(deadline, || self.bundled.unload())?;
        settle_bundled(deadline, || self.bundled.select(id))
    }
    pub(super) fn unload_speech(&self) -> jargon_speech::Result<()> {
        self.speech.unload()?;
        self.speech_lease
            .lock()
            .map_err(|_| jargon_speech::SpeechError::StateUnavailable)?
            .take();
        Ok(())
    }
    /// Background warm load of the selected model at launch, so the first shortcut
    /// press records immediately instead of waiting on (or cancelling during) a load.
    pub(crate) fn warm_speech(&self) {
        let rt = self.clone();
        std::thread::spawn(move || {
            if rt
                .speech
                .status()
                .is_ok_and(|s| s.selected_model_id.is_some() && s.loaded_model_id.is_none())
            {
                let _ = rt.load_speech(&CancellationToken::new());
            }
        });
    }
    /// Loads the selected speech model, waiting out a load already in progress
    /// (the launch warm load, or the one started when a recording opened the
    /// microphone) instead of failing "busy" on the first press after launch.
    pub(super) fn load_speech(&self, cancel: &CancellationToken) -> jargon_speech::Result<()> {
        wait_while_busy(cancel, Instant::now() + SPEECH_LOAD_WAIT, || {
            self.load_speech_once(cancel)
        })
    }
    fn load_speech_once(&self, cancel: &CancellationToken) -> jargon_speech::Result<()> {
        self.bundled
            .unload()
            .map_err(|e| jargon_speech::SpeechError::Runtime(e.to_string()))?;
        let mut lease = self
            .speech_lease
            .lock()
            .map_err(|_| jargon_speech::SpeechError::StateUnavailable)?;
        if lease.is_none() {
            *lease = Some(
                self.inference_gate
                    .try_acquire(HeavyKind::Asr)
                    .map_err(|e| jargon_speech::SpeechError::Runtime(e.to_string()))?,
            );
        }
        // A cancelled warm load can retain its existing native model. Keep the
        // lease conservatively until unload positively completes.
        self.speech.load_with_cancel(cancel)
    }
    pub(super) fn rewrite_connection(&self) -> Result<jargon_compose::Connection, String> {
        if self.is_router() {
            self.router_service()?
                .connection()
                .map_err(|e| e.to_string())
        } else if self.is_direct() {
            self.direct_service()?
                .connection()
                .map_err(|e| e.to_string())
        } else if self.is_anthropic() {
            self.anthropic_service()?
                .connection()
                .map_err(super::anthropic::describe)
        } else if self.is_chatgpt() {
            self.chatgpt.connection()
        } else if let Some(provider) = self.cli_provider() {
            Ok(crate::local_cli::connection(provider))
        } else if self.is_bundled() {
            self.bundled.connection().map_err(|e| e.to_string())
        } else {
            self.local_endpoint.connection().map_err(|e| e.to_string())
        }
    }
    pub(super) fn rewrite_labels(&self) -> Result<(String, String), String> {
        // Each API route names the model its own service will put in the request
        // body (the same value the preview and the reply check use), so the label
        // cannot drift from what is sent. The constants are only the fallback for
        // a route whose service is not up yet.
        if self.is_router() {
            let model = self
                .router_service()
                .and_then(|service| service.snapshot().map_err(|error| error.to_string()))
                .map(|snapshot| snapshot.connection.model)
                .unwrap_or_else(|_| jargon_openrouter::OPENROUTER_MODEL.into());
            Ok(("OpenRouter".into(), model))
        } else if self.is_direct() {
            let model = self
                .direct_service()
                .and_then(|service| service.snapshot().map_err(|error| error.to_string()))
                .map(|snapshot| snapshot.model)
                .unwrap_or_else(|_| jargon_direct_api::MODEL.into());
            Ok(("OpenAI API".into(), model))
        } else if self.is_anthropic() {
            let model = self
                .anthropic_service()
                .and_then(|service| service.model().map_err(|error| error.to_string()))
                .unwrap_or_else(|_| jargon_direct_api::anthropic::MODEL.into());
            Ok(("Anthropic API".into(), model))
        } else if self.is_chatgpt() {
            Ok(("ChatGPT plan".into(), self.chatgpt.model()?))
        } else if let Some(provider) = self.cli_provider() {
            Ok((provider.label().into(), provider.binary().into()))
        } else if self.is_bundled() {
            let id = self
                .bundled
                .snapshot()
                .map_err(|e| e.to_string())?
                .selected_model_id
                .ok_or("Select a rewriting model.")?;
            let name = self
                .bundled
                .catalog()
                .iter()
                .find(|m| m.id == id)
                .ok_or("The selected model is unavailable.")?
                .name;
            Ok(("On this Mac".into(), name.into()))
        } else {
            let model = self
                .local_endpoint
                .snapshot()
                .map_err(|e| e.to_string())?
                .profile
                .ok_or("Connect a local endpoint.")?
                .model;
            Ok(("Local endpoint".into(), model))
        }
    }
    fn bundled_status(&self) -> Result<serde_json::Value, String> {
        let snapshot = self.bundled.snapshot().map_err(|e| e.to_string())?;
        let bundled = self.is_bundled();
        let available = if self.is_router() {
            self.router_service()
                .and_then(|s| s.connection().map_err(|e| e.to_string()))
                .is_ok()
        } else if self.is_direct() {
            self.direct_service()
                .and_then(|s| s.connection().map_err(|e| e.to_string()))
                .is_ok()
        } else if self.is_anthropic() {
            self.anthropic_service()
                .and_then(|s| s.connection().map_err(|e| e.to_string()))
                .is_ok()
        } else if self.is_chatgpt() {
            self.chatgpt.connection().is_ok()
        } else if self.is_cli() {
            true
        } else if bundled {
            snapshot
                .selected_model_id
                .as_ref()
                .is_some_and(|id| snapshot.models.iter().any(|m| &m.id == id && m.verified))
        } else {
            self.local_endpoint.connection().is_ok()
        };
        Ok(
            serde_json::json!({"catalog":self.bundled.catalog(),"snapshot":snapshot,"route":if self.is_router() {"openrouter"} else if self.is_direct() {"direct_api"} else if self.is_anthropic() {"anthropic_api"} else if self.is_chatgpt() {"chatgpt"} else if self.is_cli() {"local_cli"} else if bundled {"bundled"} else {"local_endpoint"},"available":available}),
        )
    }
    pub(crate) fn publish_bundled(&self, app: &tauri::AppHandle) {
        if let Ok(status) = self.bundled_status() {
            if let Some(shell) = app.try_state::<crate::shell::Shell>() {
                shell.set_jargon_available(status["available"].as_bool().unwrap_or(false));
            }
            let _ = app.emit_to("main", "bundled-status-v1", status);
        }
    }
    pub(super) async fn prepare_rewriter(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
    ) -> Result<Option<ComposeCancel>, String> {
        if !self.is_bundled() || self.bundled.connection().is_ok() {
            return Ok(None);
        }
        let reservation = self.reserve_maintenance()?;
        let cancel = ComposeCancel::new();
        {
            let mut a = self.authority()?;
            a.coordinator.text(key, false).map_err(|e| e.message)?;
            let sequence = a
                .composition
                .view
                .as_ref()
                .map_or(0, |v| v.sequence.saturating_add(1));
            if let Some(previous) = a.composition.cancel.take() {
                previous.cancel();
            }
            a.composition.cancel = Some(cancel.clone());
            a.composition.view = Some(jargon_domain::composition_contract::CompositionView {
                session: key.clone(),
                sequence,
                phase: jargon_domain::composition_contract::CompositionPhase::Composing,
                review: None,
                error: None,
                input: None,
                remote_preview: None,
                remote_error: None,
                auto_deliver: a.composition.auto.as_ref().is_some_and(|x| x.owns(key)),
            });
        }
        self.publish_composition(app);
        let result = self.load_bundled_settled(&cancel).await;
        self.publish_bundled(app);
        let result = result.and_then(|()| {
            let a = self.authority()?;
            a.coordinator.text(key, false).map_err(|e| e.message)?;
            if cancel.is_cancelled() {
                return Err("Composition cancelled.".into());
            }
            Ok(())
        });
        if let Err(error) = &result {
            if let Ok(mut a) = self.authority() {
                if a.coordinator.is_current(key) {
                    if let Some(view) = a.composition.view.as_mut() {
                        view.sequence = view.sequence.saturating_add(1);
                        view.phase = jargon_domain::composition_contract::CompositionPhase::Failed;
                        view.error = Some(error.clone());
                    }
                }
            }
            self.publish_composition(app);
        }
        drop(reservation);
        result.map(|()| Some(cancel))
    }
}

#[tauri::command]
pub async fn bundled_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<serde_json::Value, String> {
    let command: BundledCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        4096,
        "Model request exceeds the limit.",
        "Unsupported model request.",
    )?;
    let rt = app.state::<Runtime>().inner().clone();
    if matches!(command, BundledCommand::Status {}) {
        return rt.bundled_status();
    }
    if matches!(command, BundledCommand::Cancel {}) {
        if let Ok(a) = rt.authority() {
            if let Some(cancel) = &a.composition.cancel {
                cancel.cancel();
            }
        }
        rt.bundled.cancel_current().map_err(|e| e.to_string())?;
        return rt.bundled_status();
    }
    let reservation = rt.reserve_maintenance()?;
    let cancel = ComposeCancel::new();
    {
        let mut a = rt.authority()?;
        a.composition.clear();
        a.model_failure = None;
        a.invalidate_screenshot();
        a.invalidate_reply();
        a.selection.clear();
        a.window.clear();
        a.invocation.revoke();
        a.preparation.clear();
        a.composition.cancel = Some(cancel.clone());
    }
    let imported = if matches!(command, BundledCommand::Import { .. }) {
        pick_files(&app).await?
    } else {
        None
    };
    let handle = app.clone();
    let result = async {
        let progress = move |progress| {
            let _ = handle.emit_to("main", "bundled-progress-v1", progress);
        };
        match command {
            BundledCommand::Download { id } => rt
                .bundled
                .install_download(&id, &cancel, progress)
                .await
                .map_err(|e| e.to_string())?,
            BundledCommand::Import { id } => {
                if let Some((runtime, model)) = imported {
                    rt.bundled
                        .import_files(&id, &runtime, &model, &cancel, progress)
                        .await
                        .map_err(|e| e.to_string())?;
                }
            }
            BundledCommand::Select { id } => {
                rt.commit_maintenance(reservation.generation(), || {
                    rt.select_bundled(&id)?;
                    rt.local_endpoint.disconnect().map_err(|e| e.to_string())?;
                    rt.deactivate_direct(&app.state::<crate::settings::SettingsState>())?;
                    rt.deactivate_router(&app.state::<crate::settings::SettingsState>())?;
                    rt.rewrite_route.store(1, Ordering::Release);
                    Ok(())
                })?;
            }
            BundledCommand::Remove { id } => rt.bundled.remove(&id).map_err(|e| e.to_string())?,
            BundledCommand::Load {} => {
                rt.load_bundled_settled(&cancel).await?;
            }
            BundledCommand::Unload {} => rt.bundled.unload().map_err(|e| e.to_string())?,
            _ => {}
        }
        Ok::<(), String>(())
    }
    .await;
    rt.publish_bundled(&app);
    result?;
    rt.bundled_status()
}

async fn pick_files(
    app: &tauri::AppHandle,
) -> Result<Option<(std::path::PathBuf, std::path::PathBuf)>, String> {
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        let files = {
            let pick = jargon_domain::native::pick_rewrite_file;
            pick(0).and_then(|runtime| pick(1).map(|model| (runtime, model)))
        };
        #[cfg(not(target_os = "macos"))]
        let files = None;
        let _ = send.send(files);
    })
    .map_err(|_| "Could not open model import.")?;
    tauri::async_runtime::spawn_blocking(move || receive.recv())
        .await
        .map_err(|_| "Model picker failed.")?
        .map_err(|_| "Model picker closed.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Qualification against explicitly supplied synthetic assets: the production gate helpers
    /// and adapters, never microphone or UI proof. Needs local model files, so it is ignored.
    #[test]
    #[ignore]
    fn qualify_local_pipeline() -> Result<(), Box<dyn std::error::Error>> {
        let var = |name: &str| {
            std::env::var(name).map_err(|_| {
                format!("Set {name}: speech fixture root, bundled fixture root and synthetic WAV.")
            })
        };
        let runtime = Runtime::with_rewrite_root(
            var("JARGON_QUALIFY_SPEECH_ROOT")?.into(),
            var("JARGON_QUALIFY_BUNDLED_ROOT")?.into(),
            Arc::new(crate::chatgpt::ChatgptState::default()),
        )?;
        runtime.speech.select(jargon_speech::PARAKEET_ID)?;
        runtime.bundled.select(
            &std::env::var("JARGON_QUALIFY_MODEL")
                .unwrap_or_else(|_| jargon_bundled_rewrite::LARGE_ID.into()),
        )?;
        let wav = std::fs::read(var("JARGON_QUALIFY_WAV")?)?;
        if wav.len() < 44 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
            return Err("Expected synthetic PCM WAV.".into());
        }
        let mut offset = 12;
        let mut data = None;
        let mut rate = None;
        while offset + 8 <= wav.len() {
            let size = u32::from_le_bytes(wav[offset + 4..offset + 8].try_into()?) as usize;
            let body = offset + 8;
            let end = body.checked_add(size).ok_or("Invalid WAV size")?;
            if end > wav.len() {
                return Err("Truncated WAV".into());
            }
            if &wav[offset..offset + 4] == b"fmt " {
                if size < 16
                    || wav[body..body + 4] != [1, 0, 1, 0]
                    || wav[body + 14..body + 16] != [16, 0]
                {
                    return Err("Expected mono16 PCM".into());
                }
                rate = Some(u32::from_le_bytes(wav[body + 4..body + 8].try_into()?));
            } else if &wav[offset..offset + 4] == b"data" {
                data = Some(&wav[body..end]);
            }
            offset = end + (size % 2);
        }
        let samples: Vec<f32> = data
            .ok_or("Missing WAV data")?
            .chunks_exact(2)
            .map(|v| i16::from_le_bytes([v[0], v[1]]) as f32 / 32768.0)
            .collect();
        let begin = Instant::now();
        runtime.load_speech(&CancellationToken::new())?;
        assert_eq!(runtime.inference_gate.active()?, Some(HeavyKind::Asr));
        let text = runtime.speech.transcribe(
            &samples,
            rate.ok_or("Missing sample rate")?,
            &CancellationToken::new(),
        )?;
        let asr_ms = begin.elapsed().as_millis();
        let warm_cancel = CancellationToken::new();
        warm_cancel.cancel();
        assert!(matches!(
            runtime.load_speech(&warm_cancel),
            Err(jargon_speech::SpeechError::Cancelled)
        ));
        assert_eq!(runtime.inference_gate.active()?, Some(HeavyKind::Asr));
        eprintln!("PASS: warm cancelled speech load retains its exclusive inference lease");
        tauri::async_runtime::block_on(async {
            assert!(matches!(
                runtime.bundled.load(ComposeCancel::new()).await,
                Err(jargon_bundled_rewrite::Error::HeavyInferenceBusy)
            ));
            eprintln!("PASS: bundled loading refuses concurrent resident ASR");
            runtime.unload_speech()?;
            assert_eq!(runtime.inference_gate.active()?, None);
            let begin = Instant::now();
            runtime.bundled.load(ComposeCancel::new()).await?;
            let rewrite_load_ms = begin.elapsed().as_millis();
            eprintln!("PASS: bundled model loaded after speech unload");
            assert_eq!(runtime.inference_gate.active()?, Some(HeavyKind::Compose));
            let prefs = jargon_vault::Preferences::default();
            let request = jargon_domain::composition_request::build_request(
                &DictationKey {
                    session_id: "synthetic-native-pipeline".into(),
                    generation: 1,
                    revision_id: 1,
                },
                1,
                text.clone(),
                &prefs,
                1,
                jargon_domain::composition_request::ComposeOptions::from(&prefs),
                runtime.bundled.connection()?,
                None,
                false,
                false,
            )?;
            let identity = request.identity.clone();
            let policy = request.policy.clone();
            let jargon_bundled_rewrite::LocalPreparation::Prepared(prepared) = runtime
                .bundled
                .prepare(request, &identity, &policy, ComposeCancel::new())
                .await?
            else {
                return Err("Unexpected bypass".into());
            };
            let response = runtime.bundled.dispatch(*prepared).await?;
            let validated = response.validate(&identity, &policy, &jargon_compose::NoCapabilities);
            let (rewrite, invalid) = match validated {
                Ok(value) => (
                    serde_json::json!({"validation":"PASS","result":value.result,"finalText":value.final_text}),
                    None,
                ),
                Err(error) => (
                    serde_json::json!({"validation":"FAIL","error":error.to_string()}),
                    Some(error.to_string()),
                ),
            };
            let resources = runtime.bundled.snapshot()?.resources;
            runtime.load_speech(&CancellationToken::new())?;
            assert_eq!(runtime.inference_gate.active()?, Some(HeavyKind::Asr));
            assert!(runtime.bundled.snapshot()?.loaded_model_id.is_none());
            runtime.unload_speech()?;
            assert_eq!(runtime.inference_gate.active()?, None);
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({"scope":"synthetic WAV; production Runtime gate and local adapters; no microphone or GUI claim","asrMs":asr_ms,"rewriteLoadMs":rewrite_load_ms,"original":text,"rewrite":rewrite,"exclusiveGate":"PASS","warmCancelledLoadRetainsLease":"PASS","speechRewriteSpeech":"PASS","unload":"PASS","resources":resources})
                )?
            );
            if let Some(error) = invalid {
                return Err(format!("Bundled rewrite failed validation: {error}").into());
            }
            Ok::<(), Box<dyn std::error::Error>>(())
        })
    }

    #[test]
    fn a_busy_model_service_is_waited_out_and_then_named_plainly() {
        use jargon_bundled_rewrite::Error;
        let mut calls = 0;
        let settled = settle_bundled(Instant::now() + Duration::from_secs(5), || {
            calls += 1;
            if calls < 3 {
                Err(Error::Busy)
            } else {
                Ok(calls)
            }
        });
        assert_eq!(
            settled,
            Ok(3),
            "a load that finishes in time is not an error"
        );

        let stuck = settle_bundled(Instant::now(), || Err::<(), _>(Error::Busy));
        assert_eq!(stuck, Err(MODEL_BUSY.to_string()));

        let other = settle_bundled(Instant::now() + Duration::from_secs(5), || {
            Err::<(), _>(Error::NotInstalled)
        });
        assert_eq!(other, Err(Error::NotInstalled.to_string()));
    }
}
