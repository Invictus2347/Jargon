//! Explicit native setup and one-use skill handoff. No renderer-supplied path or account authority.
use super::*;
use jargon_domain::invocation_codex::{self, isolated_profile::IsolatedProfile};
use jargon_domain::{invocation_context::*, invocation_contract::*};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroizing;
const POLICY_REVISION: u32 = 1;

fn diagnostic_outcome(phase: InvocationPhase) -> jargon_domain::diagnostics::DiagnosticOutcome {
    use jargon_domain::diagnostics::DiagnosticOutcome;
    match phase {
        InvocationPhase::Completed => DiagnosticOutcome::Succeeded,
        InvocationPhase::Cancelled | InvocationPhase::CancelledBeforeDispatch => {
            DiagnosticOutcome::Cancelled
        }
        InvocationPhase::OutcomeUnknown => DiagnosticOutcome::OutcomeUnknown,
        _ => DiagnosticOutcome::Failed,
    }
}
struct SkillReview {
    id: String,
    created: Instant,
    plan_hash: String,
    descriptor: jargon_capabilities::CapabilityDescriptorV1,
    project: PathBuf,
    source: PathBuf,
    hash: String,
    body: Zeroizing<String>,
    request: Zeroizing<String>,
    model: String,
    registry_epoch: u32,
}
#[derive(Default)]
pub(super) struct InvocationHost {
    broker: InvocationBroker,
    session: Option<DictationKey>,
    sequence: u64,
    cancel: Arc<AtomicBool>,
    profile: Option<PathBuf>,
    executable: Option<(PathBuf, String)>,
    review: Option<SkillReview>,
    plan_hash: Option<String>,
    registry_epoch: Option<u32>,
    notice: String,
}
impl InvocationHost {
    pub(super) fn revoke(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.broker.revoke();
        self.review = None;
        self.plan_hash = None;
        self.registry_epoch = None;
        self.session = None;
        self.notice = "Previous handoff authority was cleared. A submitted task may already have effects; inspect Codex if its outcome is uncertain.".into();
        self.sequence = self.sequence.saturating_add(1);
    }
    fn view(&self, key: &DictationKey) -> InvocationHostView {
        let bound = self.session.as_ref() == Some(key);
        InvocationHostView {
            session: key.clone(),
            invocation: if bound {
                self.broker.view()
            } else {
                InvocationView {
                    review: None,
                    receipt: None,
                }
            },
            profile_path: self.profile.as_ref().map(|p| p.display().to_string()),
            executable_selected: self.executable.is_some(),
            skill_review: self
                .review
                .as_ref()
                .filter(|_| bound)
                .filter(|r| r.created.elapsed() < Duration::from_secs(300))
                .map(|r| InvocationSkillReview {
                    id: r.id.clone(),
                    name: r.descriptor.name.clone(),
                    body: r.body.to_string(),
                    model: r.model.clone(),
                    source: r.source.display().to_string(),
                    expires_in_ms: Duration::from_secs(300)
                        .saturating_sub(r.created.elapsed())
                        .as_millis() as u32,
                }),
            notice: self.notice.clone(),
        }
    }
}
fn err(error: InvocationError) -> String {
    format!("Codex destination unavailable ({error:?}). Review setup and prepare again; nothing is retried automatically.")
}
fn hash_file(path: &Path, max: u64) -> Result<String, String> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).map_err(|_| "Selected file unavailable.")?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > max {
        return Err("Select a bounded regular file without symbolic links.".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Cannot read selected file.")?;
    let opened = file
        .metadata()
        .map_err(|_| "Cannot inspect selected file.")?;
    if !opened.is_file() || opened.len() > max {
        return Err("Selected file is not a bounded regular file.".into());
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut size = 0;
    loop {
        let n = file
            .read(&mut buffer)
            .map_err(|_| "Could not verify file.")?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > max {
            return Err("Selected file exceeds limit.".into());
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn pick_executable(app: &tauri::AppHandle) -> Result<Option<PathBuf>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        let path = jargon_domain::native::pick_codex_executable();
        #[cfg(not(target_os = "macos"))]
        let path = None;
        let _ = tx.send(path);
    })
    .map_err(|_| "Could not open executable picker.")?;
    rx.recv()
        .map_err(|_| "Executable picker unavailable.".into())
}
fn profile_root(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let parent = app
        .path()
        .app_data_dir()
        .map_err(|_| "Private app storage unavailable.")?;
    let canonical =
        std::fs::canonicalize(&parent).map_err(|_| "Private app storage unavailable.")?;
    if canonical != parent {
        return Err("Private app storage changed.".into());
    }
    Ok(parent.join("codex-skill-profile-v1"))
}
fn current<'a>(a: &'a mut Authority, key: &DictationKey) -> Result<&'a mut InvocationHost, String> {
    a.coordinator.text(key, false).map_err(|e| e.message)?;
    if a.mapping_options.literal {
        a.invocation.revoke();
        return Err("Literal mode does not run skills.".into());
    }
    Ok(&mut a.invocation)
}
impl Runtime {
    pub(crate) fn publish_invocation(&self, app: &tauri::AppHandle, key: &DictationKey) {
        if let Ok(a) = self.authority() {
            if a.coordinator.is_current(key) {
                let _ = app.emit_to("main", "invocation-status-v1", a.invocation.view(key));
            }
        }
    }
}
#[tauri::command]
pub async fn invocation_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<InvocationHostView, String> {
    let command: InvocationHostCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        8192,
        "Invocation command exceeds the limit.",
        "Unsupported invocation command.",
    )?;
    let key = command.session().clone();
    let rt = app.state::<Runtime>().inner().clone();
    if let Some(view) = answer_under_lock(&rt, &app, &key, &command)? {
        return Ok(view);
    }
    match command {
        InvocationHostCommand::Run { plan_id, .. } => start_run(&rt, &app, &key, &plan_id),
        setup => configure(rt, app, key, setup).await,
    }
}
fn announce(app: &tauri::AppHandle, view: InvocationHostView) -> InvocationHostView {
    let _ = app.emit_to("main", "invocation-status-v1", &view);
    view
}
/// Every command first needs the current session; these four are answered under that lock.
fn answer_under_lock(
    rt: &Runtime,
    app: &tauri::AppHandle,
    key: &DictationKey,
    command: &InvocationHostCommand,
) -> Result<Option<InvocationHostView>, String> {
    let mut a = rt.authority()?;
    let host = current(&mut a, key)?;
    Ok(Some(match command {
        InvocationHostCommand::Get { .. } => host.view(key),
        InvocationHostCommand::Disconnect { .. } => {
            host.revoke();
            host.executable = None;
            host.profile = None;
            host.notice = "Disconnected. The isolated profile and its login remain on this Mac; no credentials were deleted.".into();
            announce(app, host.view(key))
        }
        InvocationHostCommand::Cancel { operation_id, .. } => {
            host.broker.cancel(key, operation_id).map_err(err)?;
            announce(app, host.view(key))
        }
        InvocationHostCommand::DenyApproval {
            operation_id,
            request_id,
            ..
        } => {
            host.broker
                .decide(key, operation_id, request_id, false)
                .map_err(err)?;
            announce(app, host.view(key))
        }
        _ => return Ok(None),
    }))
}
fn start_run(
    rt: &Runtime,
    app: &tauri::AppHandle,
    key: &DictationKey,
    plan_id: &str,
) -> Result<InvocationHostView, String> {
    let reservation = rt.reserve_maintenance()?;
    let work = {
        let mut a = rt.authority()?;
        current(&mut a, key)?;
        let plan_hash = a
            .invocation
            .plan_hash
            .clone()
            .ok_or("Prepare and review a skill first.")?;
        let text = a.coordinator.text(key, false).map_err(|e| e.message)?;
        let (_, _, _, epoch) = a.preparation.invocation_input(app, key, &plan_hash, text)?;
        if a.invocation.registry_epoch != Some(epoch) {
            a.invocation.revoke();
            return Err("Destination changed. Prepare again.".into());
        }
        let work = a
            .invocation
            .broker
            .begin_run(key, plan_id, POLICY_REVISION)
            .map_err(err)?;
        a.invocation.notice =
            "Run requested. Follow the destination receipt below; no automatic retry is performed."
                .into();
        work
    };
    let worker = rt.clone();
    let handle = app.clone();
    let worker_key = key.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let started = Instant::now();
        let receipt = work.run();
        let outcome = receipt
            .map(|receipt| diagnostic_outcome(receipt.phase))
            .unwrap_or(jargon_domain::diagnostics::DiagnosticOutcome::Failed);
        drop(reservation);
        diagnostics::record(
            &handle,
            jargon_domain::diagnostics::DiagnosticStage::Invocation,
            outcome,
            started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32,
        );
        worker.publish_invocation(&handle, &worker_key);
    });
    let a = rt.authority()?;
    Ok(announce(app, a.invocation.view(key)))
}
/// Setup steps run off the main thread; each one re-checks that it is still the latest.
async fn configure(
    rt: Runtime,
    app: tauri::AppHandle,
    key: DictationKey,
    command: InvocationHostCommand,
) -> Result<InvocationHostView, String> {
    let (sequence, cancel) = {
        let mut a = rt.authority()?;
        let host = current(&mut a, &key)?;
        // Confirmation consumes the exact pending review below; other setup changes revoke it.
        if !matches!(command, InvocationHostCommand::ConfirmSkill { .. }) {
            host.revoke();
        }
        host.sequence = host.sequence.saturating_add(1);
        host.session = Some(key.clone());
        host.cancel.store(true, Ordering::Release);
        host.cancel = Arc::new(AtomicBool::new(false));
        (host.sequence, host.cancel.clone())
    };
    let reservation = rt.reserve_maintenance()?;
    tauri::async_runtime::spawn_blocking(move || {
        let _reservation = reservation;
        let step = DestinationSetup {
            rt: &rt,
            app: &app,
            key: &key,
            sequence,
            cancel: &cancel,
        };
        match command {
            InvocationHostCommand::CreateProfile { .. } => step.create_profile()?,
            InvocationHostCommand::ChooseExecutable { .. } => step.choose_executable()?,
            InvocationHostCommand::ReviewSkill {
                plan_hash, model, ..
            } => step.review_skill(plan_hash, model)?,
            InvocationHostCommand::ConfirmSkill {
                review_id,
                allow_personal_account_use,
                allow_read_only_scope,
                ..
            } => {
                if !allow_personal_account_use || !allow_read_only_scope {
                    return Err("Confirm personal-account discovery and the isolated read-only scope separately.".into());
                }
                step.confirm_skill(review_id)?
            }
            _ => return Err("Unsupported setup action.".into()),
        }
        let a = rt.authority()?;
        if !a.coordinator.is_current(&key) || a.invocation.sequence != sequence {
            return Err("Destination setup was cancelled.".into());
        }
        Ok(announce(&app, a.invocation.view(&key)))
    })
    .await
    .map_err(|_| "Destination worker unavailable.".to_string())?
}
struct DestinationSetup<'a> {
    rt: &'a Runtime,
    app: &'a tauri::AppHandle,
    key: &'a DictationKey,
    sequence: u64,
    cancel: &'a AtomicBool,
}
impl DestinationSetup<'_> {
    /// The authority, while this setup step is still the latest for the current session.
    fn ensure(&self) -> Result<std::sync::MutexGuard<'_, Authority>, String> {
        let mut a = self.rt.authority()?;
        current(&mut a, self.key)?;
        if a.invocation.sequence != self.sequence || self.cancel.load(Ordering::Acquire) {
            return Err("Destination setup was cancelled.".into());
        }
        Ok(a)
    }
    fn create_profile(&self) -> Result<(), String> {
        let root = profile_root(self.app)?;
        let profile = if root.exists() {
            IsolatedProfile::reopen(&root)
        } else {
            IsolatedProfile::create(&root)
        }
        .map_err(err)?;
        let mut a = self.ensure()?;
        a.invocation.profile = Some(profile.home().to_owned());
        a.invocation.notice = "Isolated profile ready. Sign into a personal ChatGPT account in this profile separately, then review a skill. Jargon has not opened a login or contacted a provider.".into();
        Ok(())
    }
    fn choose_executable(&self) -> Result<(), String> {
        let selected = pick_executable(self.app)?;
        let executable = selected
            .map(|path| {
                let canonical =
                    std::fs::canonicalize(path).map_err(|_| "Selected executable unavailable.")?;
                let hash = hash_file(&canonical, 512 * 1024 * 1024)?;
                Ok::<_, String>((canonical, hash))
            })
            .transpose()?;
        let mut a = self.ensure()?;
        a.invocation.executable = executable;
        a.invocation.notice = "Executable selected and fingerprinted. It has not been launched; the supported version is checked during explicit discovery.".into();
        Ok(())
    }
    fn review_skill(&self, plan_hash: String, model: String) -> Result<(), String> {
        if model.is_empty()
            || model.len() > 128
            || !model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
        {
            return Err("Enter the exact supported Codex model ID.".into());
        }
        let (descriptor, project, request, epoch) = {
            let a = self.ensure()?;
            let text = a.coordinator.text(self.key, false).map_err(|e| e.message)?;
            a.preparation
                .invocation_input(self.app, self.key, &plan_hash, text)?
        };
        if descriptor.provenance.source_key != format!("{}/SKILL.md", descriptor.name) {
            return Err("Skill source provenance is invalid.".into());
        }
        let source = project
            .join(".agents/skills")
            .join(&descriptor.provenance.source_key);
        let project = std::fs::canonicalize(project).map_err(|_| "Project unavailable.")?;
        if std::fs::canonicalize(&source).map_err(|_| "Skill unavailable.")? != source
            || !source.starts_with(&project)
        {
            return Err("Skill path changed or contains a symbolic link.".into());
        }
        let body = jargon_capabilities::read_skill_for_review(&project, &descriptor)
            .map_err(|e| e.to_string())?;
        let hash = format!("{:x}", Sha256::digest(body.as_bytes()));
        let mut a = self.ensure()?;
        a.invocation.review = Some(SkillReview {
            id: uuid::Uuid::new_v4().to_string(),
            created: Instant::now(),
            plan_hash,
            descriptor,
            project,
            source,
            hash,
            body: Zeroizing::new(body),
            request: Zeroizing::new(request),
            model,
            registry_epoch: epoch,
        });
        a.invocation.notice = "Review the entire skill. Only this file will be copied; scripts/assets/project context are excluded. Confirm discovery separately; Run remains a later explicit action.".into();
        Ok(())
    }
    fn confirm_skill(&self, review_id: String) -> Result<(), String> {
        let (review, profile_path, executable) = {
            let mut a = self.ensure()?;
            let host = &mut a.invocation;
            if host.review.as_ref().is_none_or(|r| {
                r.id != review_id || r.created.elapsed() >= Duration::from_secs(300)
            }) {
                return Err("Skill review expired or changed.".into());
            }
            let profile = host
                .profile
                .clone()
                .ok_or("Create the isolated profile first.")?;
            let executable = host
                .executable
                .clone()
                .ok_or("Choose the installed Codex executable first.")?;
            (
                host.review.take().ok_or("Review unavailable.")?,
                profile,
                executable,
            )
        };
        let profile = IsolatedProfile::reopen(&profile_path).map_err(err)?;
        let skill = self.install_skill(&profile, &review)?;
        let discovery = invocation_codex::discover_isolated(
            &executable.0,
            &executable.1,
            &profile,
            self.cancel,
        )
        .map_err(err)?;
        let descriptor_hash = invocation_codex::skill_descriptor_binding(
            &discovery.skills,
            profile.home(),
            &review.descriptor.name,
            &skill,
        )
        .map_err(err)?;
        let admission = CodexAdmission {
            executable: executable.0,
            executable_sha256: executable.1,
            version: "0.153.4".into(),
            model_provider: "openai".into(),
            model: review.model,
            project: review.project,
            skill_path: skill,
            skill_name: review.descriptor.name,
            skill_sha256: review.hash,
            descriptor_sha256: descriptor_hash,
            account_sha256: discovery.account_binding,
            account_label: discovery.account_label,
            policy_revision: POLICY_REVISION,
            capability_revision: review.descriptor.revision,
            read_only_review_reference: format!("explicit-user-review:{review_id}"),
            isolated_home: profile.home().to_owned(),
            isolated_config_sha256: profile.config_hash().into(),
            effective_config_sha256: discovery.effective_config_sha256,
        };
        let plan =
            InvocationPlan::reviewed(self.key.clone(), admission, review.request.to_string())
                .map_err(err)?;
        let mut a = self.ensure()?;
        let text = a.coordinator.text(self.key, false).map_err(|e| e.message)?;
        let (_, _, _, epoch) =
            a.preparation
                .invocation_input(self.app, self.key, &review.plan_hash, text)?;
        if epoch != review.registry_epoch {
            return Err("Catalog changed during discovery. Review again.".into());
        }
        a.invocation.broker.prepare(plan).map_err(err)?;
        a.invocation.plan_hash = Some(review.plan_hash);
        a.invocation.registry_epoch = Some(epoch);
        a.invocation.notice = "Account and isolated destination checked. Review the exact request, then choose Run. Provider usage may apply; no task has been submitted.".into();
        Ok(())
    }
    /// The reviewed bytes, installed once into the isolated profile; an existing copy must match.
    fn install_skill(
        &self,
        profile: &IsolatedProfile,
        review: &SkillReview,
    ) -> Result<PathBuf, String> {
        let installed = profile
            .home()
            .join("skills")
            .join(&review.descriptor.name)
            .join("SKILL.md");
        let _a = self.ensure()?;
        if installed.exists() {
            if std::fs::canonicalize(&installed).map_err(|_| "Installed skill unavailable.")?
                != installed
                || hash_file(&installed, 65536)? != review.hash
            {
                return Err("The installed skill differs. Disconnect, quit Jargon and rename only that skill folder inside the displayed profile’s skills directory to a backup outside skills. Keep profile configuration and login files. Reopen, review the current skill again, then confirm setup.".into());
            }
            Ok(installed)
        } else {
            profile
                .install_reviewed_bytes(
                    &review.descriptor.name,
                    review.body.as_bytes(),
                    &review.hash,
                )
                .map_err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_invocation_is_not_reported_as_failure_or_success() {
        assert_eq!(
            diagnostic_outcome(InvocationPhase::OutcomeUnknown),
            jargon_domain::diagnostics::DiagnosticOutcome::OutcomeUnknown
        );
        assert_eq!(
            diagnostic_outcome(InvocationPhase::Completed),
            jargon_domain::diagnostics::DiagnosticOutcome::Succeeded
        );
        assert_eq!(
            diagnostic_outcome(InvocationPhase::CancelledBeforeDispatch),
            jargon_domain::diagnostics::DiagnosticOutcome::Cancelled
        );
    }
    fn plan(key: &DictationKey) -> InvocationPlan {
        InvocationPlan::reviewed(
            key.clone(),
            CodexAdmission {
                executable: PathBuf::from("/no-executable-may-start"),
                executable_sha256: "a".repeat(64),
                version: "0.153.4".into(),
                model_provider: "openai".into(),
                model: "fixture".into(),
                project: PathBuf::from("/fixture-project"),
                skill_path: PathBuf::from("/fixture-profile/skills/review/SKILL.md"),
                skill_name: "review".into(),
                skill_sha256: "b".repeat(64),
                descriptor_sha256: "c".repeat(64),
                account_sha256: "d".repeat(64),
                account_label: "synthetic".into(),
                policy_revision: POLICY_REVISION,
                capability_revision: 1,
                read_only_review_reference: "synthetic-explicit-review".into(),
                isolated_home: PathBuf::from("/fixture-profile"),
                isolated_config_sha256: "e".repeat(64),
                effective_config_sha256: "f".repeat(64),
            },
            "Review this synthetic sentence.".into(),
        )
        .unwrap()
    }
    #[test]
    fn host_revocation_cancels_already_admitted_work_before_any_process() {
        let key = DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id: 1,
        };
        let mut host = InvocationHost {
            session: Some(key.clone()),
            ..Default::default()
        };
        let view = host.broker.prepare(plan(&key)).unwrap();
        let work = host
            .broker
            .begin_run(&key, &view.review.unwrap().plan_id, POLICY_REVISION)
            .unwrap();
        host.revoke();
        assert!(host.view(&key).invocation.review.is_none());
        assert!(host.view(&key).invocation.receipt.is_none());
        let completed_receipt = work.run().unwrap();
        let receipt = host.broker.view().receipt.unwrap();
        assert_eq!(completed_receipt.operation_id, receipt.operation_id);
        assert_eq!(completed_receipt.phase, receipt.phase);
        assert_eq!(receipt.phase, InvocationPhase::CancelledBeforeDispatch);
        assert_eq!(receipt.error, Some(InvocationError::Cancelled));
        assert!(receipt.thread_id.is_none());
    }
    #[test]
    fn host_never_returns_a_prior_sessions_review() {
        let key = DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id: 1,
        };
        let mut host = InvocationHost {
            session: Some(key.clone()),
            ..Default::default()
        };
        host.broker.prepare(plan(&key)).unwrap();
        let mut newer = key.clone();
        newer.revision_id += 1;
        assert!(host.view(&newer).invocation.review.is_none());
        assert!(host.view(&key).invocation.review.is_some());
    }
}
