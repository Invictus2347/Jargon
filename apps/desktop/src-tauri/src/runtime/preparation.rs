//! Local capability preparation. Clipboard only; no transport, insertion or Run authority.
use super::*;
use jargon_capabilities::RegistryView;
use jargon_domain::preparation::*;
use jargon_vault::{DocumentChange, DocumentKind};

#[derive(Clone)]
struct ValidationLease {
    work: CancellationToken,
    session: CancellationToken,
    registry_epoch: u32,
}
impl ValidationLease {
    fn current(&self, epoch: u32) -> bool {
        epoch == self.registry_epoch && !self.work.is_cancelled() && !self.session.is_cancelled()
    }
}
#[derive(Default)]
pub(super) struct PreparationHost {
    mode: PreparationMode,
    sequence: u32,
    scan_cancel: CancellationToken,
    catalog: Option<FrozenCatalog>,
    view: Option<PreparationView>,
}
impl PreparationHost {
    fn reserve_scan(&mut self, session: CancellationToken, registry_epoch: u32) -> ValidationLease {
        self.scan_cancel.cancel();
        self.scan_cancel = CancellationToken::new();
        ValidationLease {
            work: self.scan_cancel.clone(),
            session,
            registry_epoch,
        }
    }
    pub(super) fn clear(&mut self) {
        self.scan_cancel.cancel();
        self.sequence = self.sequence.saturating_add(1);
        self.mode = PreparationMode::Off;
        self.catalog = None;
        self.view = None;
    }
    fn initialize(&mut self, key: &DictationKey) {
        if self.view.as_ref().is_none_or(|v| &v.session != key) {
            self.scan_cancel.cancel();
            self.sequence = self.sequence.saturating_add(1);
            self.catalog = None;
            let status = if self.mode == PreparationMode::Off {
                PreparationStatus::Off
            } else {
                PreparationStatus::Unavailable
            };
            self.view = Some(PreparationView {
                session: key.clone(),
                sequence: self.sequence,
                mode: self.mode,
                status,
                candidates: vec![],
                plan: None,
                scope: None,
                notice: "Refresh to select from the current destination catalog. \
                    No capability is executed."
                    .into(),
                phrase_version: None,
                binding_saved: false,
            });
        }
    }
    fn unavailable(&mut self, message: String) {
        self.sequence = self.sequence.saturating_add(1);
        self.catalog = None;
        if let Some(v) = &mut self.view {
            v.sequence = self.sequence;
            v.mode = self.mode;
            v.status = PreparationStatus::Unavailable;
            v.plan = None;
            v.candidates.clear();
            v.scope = None;
            v.notice = message;
        }
    }
}
impl PreparationHost {
    pub(super) fn invocation_input(
        &self,
        app: &tauri::AppHandle,
        key: &DictationKey,
        hash: &str,
        request: String,
    ) -> Result<
        (
            jargon_capabilities::CapabilityDescriptorV1,
            std::path::PathBuf,
            String,
            u32,
        ),
        String,
    > {
        let epoch = app
            .state::<crate::capabilities::CapabilityState>()
            .preparation_epoch();
        let current = registry(app, epoch)?;
        let plan = checked_plan(self, hash, &current)?;
        if self.view.as_ref().is_none_or(|v| &v.session != key) || !plan.arguments.is_empty() {
            return Err(
                "Review a current self-contained skill with no separate arguments first.".into(),
            );
        }
        let row = self
            .catalog
            .as_ref()
            .ok_or("Catalog unavailable.")?
            .get(&plan.capability_id)?
            .clone();
        if row.scope.adapter != jargon_capabilities::DestinationAdapter::CodexProjectSkills
            || row.kind != jargon_capabilities::CapabilityKind::Skill
            || row.provenance.method != jargon_capabilities::SourceMethod::ProjectSkillMetadata
        {
            return Err("Run supports a reviewed project SKILL.md only; this entry remains preparation-only.".into());
        }
        let destinations = app
            .state::<crate::settings::SettingsState>()
            .with_vault(|vault| {
                jargon_capabilities::RegistryRepository::destinations(vault)
                    .map_err(|e| e.to_string())
            })?;
        let destination = destinations
            .into_iter()
            .find(|d| d.scope == row.scope)
            .ok_or("The destination changed. Refresh its catalog.")?;
        Ok((
            row,
            std::path::PathBuf::from(destination.project_root),
            request,
            epoch,
        ))
    }
}

fn phrase(a: &Authority, key: &DictationKey) -> Option<(String, String, String)> {
    let phrase = a.code_phrase.as_ref()?;
    if phrase.outcome != jargon_mappings::CodePhraseOutcome::Review
        || a.coordinator.text(key, false).ok()? != phrase.mapped_text
    {
        return None;
    }
    let version = &phrase.expanded.as_ref()?.version;
    Some((
        version.version_id.clone(),
        version.digest.clone(),
        version.mapping_id.clone(),
    ))
}
fn registry(app: &tauri::AppHandle, epoch: u32) -> Result<RegistryView, String> {
    app.state::<crate::capabilities::CapabilityState>()
        .preparation_snapshot(&app.state::<crate::settings::SettingsState>(), epoch)
}
fn checked_plan<'a>(
    host: &'a PreparationHost,
    hash: &str,
    current: &RegistryView,
) -> Result<&'a PreparationPlan, String> {
    host.catalog
        .as_ref()
        .ok_or("Refresh capability preparation first.")?
        .validate(current)?;
    host.view
        .as_ref()
        .and_then(|v| v.plan.as_ref())
        .filter(|p| p.hash == hash)
        .ok_or_else(|| {
            "The reviewed plan changed. Review the current preparation before copying or binding."
                .into()
        })
}
fn refresh(
    a: &mut Authority,
    app: &tauri::AppHandle,
    key: &DictationKey,
    epoch: u32,
) -> Result<(), String> {
    let text = a.coordinator.text(key, false).map_err(|e| e.message)?;
    let view = registry(app, epoch)?;
    let frozen = FrozenCatalog::freeze(&view)?;
    let matched = frozen.candidates(&text);
    let current_phrase = phrase(a, key);
    let binding = if let Some((_, _, mapping_id)) = &current_phrase {
        app.state::<crate::settings::SettingsState>()
            .with_vault(|vault| {
                vault
                    .get_document(DocumentKind::CapabilityBinding, mapping_id)
                    .map_err(|e| e.to_string())
            })?
            .map(|record| {
                if record.schema_version != 1 {
                    return Err("Saved binding schema is unsupported.".to_string());
                }
                serde_json::from_value::<PhraseCapabilityBinding>(record.value)
                    .map_err(|_| "Saved phrase binding is invalid. Remove or repair it.".into())
            })
            .transpose()?
    } else {
        None
    };
    let mut status = PreparationStatus::Suggestions;
    let mut notice =
        "Suggestions do not alter your prompt. Choose an entry and review its arguments."
            .to_string();
    let mut plan = None;
    let binding_saved = binding.is_some();
    if let (Some(binding), Some((version, digest, _))) = (&binding, &current_phrase) {
        match frozen.resolve_binding(binding, version, digest) {
            Ok((id, args)) if a.preparation.mode == PreparationMode::AutoPrepare => {
                let prepared = render(&frozen, &id, args, &text, key, Some(version.clone()), &[])?;
                status = prepared.status;
                notice = prepared.explanation.clone();
                plan = Some(prepared);
            }
            Ok(_) => {
                notice = "This exact phrase has a reviewed capability binding. Suggest keeps \
                    the prompt unchanged; choose it or enable Auto-prepare to prepare its metadata."
                    .into();
            }
            Err(error) => {
                status = PreparationStatus::Unavailable;
                notice = error;
            }
        }
    } else if a.preparation.mode == PreparationMode::AutoPrepare {
        if matched.len() == 1 {
            let row = frozen.get(&matched[0].id)?;
            if row.provenance.method == jargon_capabilities::SourceMethod::PersonalSkillMetadata {
                status = PreparationStatus::ChoiceRequired;
                notice = "Choose the personal skill explicitly to review its name and description in your prompt.".into();
            } else if row.arguments.iter().any(|f| f.required) {
                status = PreparationStatus::ChoiceRequired;
                notice = "Provide the required arguments before preparing this capability.".into();
            } else {
                let prepared = render(
                    &frozen,
                    &row.id,
                    std::collections::BTreeMap::new(),
                    &text,
                    key,
                    current_phrase.as_ref().map(|p| p.0.clone()),
                    &[],
                )?;
                status = prepared.status;
                notice = prepared.explanation.clone();
                plan = Some(prepared);
            }
        } else {
            status = PreparationStatus::ChoiceRequired;
            notice = if matched.is_empty() {
                "No unambiguous eligible match. Choose a capability explicitly or keep the plain prompt."
            } else {
                "Several capabilities match. Choose one; no tie was resolved automatically."
            }
            .into();
        }
    }
    let candidates = frozen
        .all_candidates()
        .into_iter()
        .filter(|c| {
            frozen.get(&c.id).is_ok_and(|r| {
                r.provenance.method != jargon_capabilities::SourceMethod::PersonalSkillMetadata
            }) || matched.iter().any(|m| m.id == c.id)
        })
        .collect();
    a.preparation.sequence = a.preparation.sequence.saturating_add(1);
    a.preparation.view = Some(PreparationView {
        session: key.clone(),
        sequence: a.preparation.sequence,
        mode: a.preparation.mode,
        status,
        candidates,
        plan,
        scope: Some(frozen.scope.clone()),
        notice,
        phrase_version: current_phrase.map(|p| p.0),
        binding_saved,
    });
    a.preparation.catalog = Some(frozen);
    Ok(())
}
/// Commands that read the current registry and so wait for personal sources to
/// be verified first.
fn needs_scan(command: &PreparationCommand) -> bool {
    matches!(
        command,
        PreparationCommand::Choose { .. }
            | PreparationCommand::Copy { .. }
            | PreparationCommand::BindPhrase { .. }
            | PreparationCommand::Refresh { .. }
            | PreparationCommand::SetMode {
                mode: PreparationMode::Suggest | PreparationMode::AutoPrepare,
                ..
            }
    )
}

/// Commands still allowed while the session dictates literally.
fn allowed_when_literal(command: &PreparationCommand) -> bool {
    matches!(
        command,
        PreparationCommand::Get { .. }
            | PreparationCommand::Clear { .. }
            | PreparationCommand::SetMode {
                mode: PreparationMode::Off,
                ..
            }
    )
}

/// Admits a command that changes preparation: the session must still own the
/// draft, and a new scan supersedes any earlier one.
fn admit(
    rt: &Runtime,
    key: &DictationKey,
    scanning: bool,
    epoch: u32,
) -> Result<ValidationLease, String> {
    let mut a = rt.authority()?;
    a.coordinator.text(key, false).map_err(|e| e.message)?;
    if scanning && a.mapping_options.literal {
        return Err("Literal mode does not prepare capabilities.".into());
    }
    a.preparation.initialize(key);
    let session_cancel = a.cancellation.clone();
    Ok(a.preparation.reserve_scan(session_cancel, epoch))
}

/// Verifies personal skill sources off the async runtime, without holding the
/// session authority.
async fn verify_sources(
    app: &tauri::AppHandle,
    lease: Option<&ValidationLease>,
    epoch: u32,
) -> Result<Result<(), String>, String> {
    let app = app.clone();
    let lease = lease.ok_or("Preparation was not admitted.")?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<crate::capabilities::CapabilityState>()
            .verify_personal_sources(epoch, &|| lease.current(epoch))
    })
    .await
    .map_err(|_| "Personal metadata verification worker stopped.".to_string())
}

#[tauri::command]
pub async fn preparation_ipc(
    app: tauri::AppHandle,
    payload: String,
) -> Result<PreparationView, String> {
    let command: PreparationCommand = jargon_domain::json_payload::decode_bounded(
        &payload,
        16384,
        "Preparation command exceeds the limit.",
        "Unsupported preparation command.",
    )?;
    // No queued worker can acquire a later registry epoch. Admission is synchronous.
    let epoch = app
        .state::<crate::capabilities::CapabilityState>()
        .preparation_epoch();
    let rt = app.state::<Runtime>();
    let key = command.session().clone();
    let scanning = needs_scan(&command);
    let reservation = if matches!(command, PreparationCommand::Get { .. }) {
        None
    } else {
        Some(admit(&rt, &key, scanning, epoch)?)
    };
    let verified = if scanning {
        verify_sources(&app, reservation.as_ref(), epoch).await?
    } else {
        Ok(())
    };
    // A cancelled/superseded worker cannot adopt a later session or registry epoch.
    let mut a = rt.authority()?;
    let current_epoch = app
        .state::<crate::capabilities::CapabilityState>()
        .preparation_epoch();
    if reservation
        .as_ref()
        .is_some_and(|lease| !lease.current(current_epoch))
        || current_epoch != epoch
    {
        return Err("Preparation was cancelled or superseded. Refresh and review again.".into());
    }
    a.coordinator.text(&key, false).map_err(|e| e.message)?;
    if a.mapping_options.literal {
        a.invocation.revoke();
        a.preparation.clear();
    }
    a.preparation.initialize(&key);
    if a.mapping_options.literal && !allowed_when_literal(&command) {
        return Err("Literal mode does not prepare capabilities.".into());
    }
    if !matches!(
        command,
        PreparationCommand::Get { .. } | PreparationCommand::Copy { .. }
    ) {
        a.invocation.revoke();
    }
    let result = verified.and_then(|()| apply(&mut a, &app, &key, epoch, command));
    if let Err(error) = result {
        a.preparation.unavailable(error);
    }
    a.preparation
        .view
        .clone()
        .ok_or_else(|| "Preparation is unavailable.".into())
}

fn apply(
    a: &mut Authority,
    app: &tauri::AppHandle,
    key: &DictationKey,
    epoch: u32,
    command: PreparationCommand,
) -> Result<(), String> {
    match command {
        PreparationCommand::Get { .. } => revalidate(a, app, epoch),
        PreparationCommand::Clear { .. }
        | PreparationCommand::SetMode {
            mode: PreparationMode::Off,
            ..
        } => {
            a.invocation.revoke();
            a.preparation.clear();
            a.preparation.initialize(key);
            Ok(())
        }
        PreparationCommand::SetMode { mode, .. } => {
            a.preparation.mode = mode;
            refresh(a, app, key, epoch)
        }
        PreparationCommand::Refresh { .. } => {
            if a.preparation.mode == PreparationMode::Off {
                return Err("Choose Suggest or Auto-prepare first.".into());
            }
            refresh(a, app, key, epoch)
        }
        PreparationCommand::Choose {
            capability_id,
            arguments_json,
            ..
        } => choose(a, app, key, epoch, &capability_id, &arguments_json),
        PreparationCommand::Copy { plan_hash, .. } => copy_plan(a, app, epoch, &plan_hash),
        PreparationCommand::BindPhrase { plan_hash, .. } => {
            bind_phrase(a, app, key, epoch, &plan_hash)
        }
        PreparationCommand::UnbindPhrase { .. } => unbind_phrase(a, app, key, epoch),
    }
}

/// A Get only checks that a catalog still in use matches the registry.
fn revalidate(a: &Authority, app: &tauri::AppHandle, epoch: u32) -> Result<(), String> {
    if let Some(catalog) = a
        .preparation
        .catalog
        .as_ref()
        .filter(|_| a.preparation.mode != PreparationMode::Off)
    {
        let current = registry(app, epoch)?;
        catalog.validate(&current)?;
    }
    Ok(())
}

fn choose(
    a: &mut Authority,
    app: &tauri::AppHandle,
    key: &DictationKey,
    epoch: u32,
    capability_id: &str,
    arguments_json: &str,
) -> Result<(), String> {
    if a.preparation.mode == PreparationMode::Off {
        return Err("Preparation is off.".into());
    }
    let text = a.coordinator.text(key, false).map_err(|e| e.message)?;
    let current = registry(app, epoch)?;
    let catalog = a
        .preparation
        .catalog
        .as_ref()
        .ok_or("Refresh preparation first.")?;
    catalog.validate(&current)?;
    let plan = render(
        catalog,
        capability_id,
        parse_arguments(arguments_json)?,
        &text,
        key,
        phrase(a, key).map(|p| p.0),
        &[],
    )?;
    a.preparation.sequence = a.preparation.sequence.saturating_add(1);
    let sequence = a.preparation.sequence;
    let v = a
        .preparation
        .view
        .as_mut()
        .ok_or("Preparation is unavailable.")?;
    v.sequence = sequence;
    v.status = plan.status;
    v.notice = plan.explanation.clone();
    v.plan = Some(plan);
    Ok(())
}

fn copy_plan(
    a: &mut Authority,
    app: &tauri::AppHandle,
    epoch: u32,
    plan_hash: &str,
) -> Result<(), String> {
    let current = registry(app, epoch)?;
    let plan = checked_plan(&a.preparation, plan_hash, &current)?;
    copy_text(&plan.rendered_text).map_err(|e| e.message)?;
    if let Some(v) = a.preparation.view.as_mut() {
        v.notice = "Reviewed prompt copied. Nothing was inserted or executed.".into();
    }
    Ok(())
}

fn bind_phrase(
    a: &mut Authority,
    app: &tauri::AppHandle,
    key: &DictationKey,
    epoch: u32,
    plan_hash: &str,
) -> Result<(), String> {
    const NOT_BINDABLE: &str = "Only an exact reviewed code-phrase expansion can be bound. \
        Invoke the saved phrase first.";
    let (version, digest, mapping_id) = phrase(a, key).ok_or(NOT_BINDABLE)?;
    let current = registry(app, epoch)?;
    let plan = checked_plan(&a.preparation, plan_hash, &current)?;
    let binding = a
        .preparation
        .catalog
        .as_ref()
        .ok_or("Catalog unavailable.")?
        .binding(plan, version.clone(), digest)?;
    app.state::<crate::settings::SettingsState>()
        .with_vault(|vault| {
            let old = vault
                .get_document(DocumentKind::CapabilityBinding, &mapping_id)
                .map_err(|e| e.to_string())?;
            vault
                .apply_documents(&[DocumentChange::Put {
                    kind: DocumentKind::CapabilityBinding,
                    id: mapping_id,
                    expected_revision: old.map(|r| r.revision),
                    schema_version: 1,
                    value: serde_json::to_value(binding).map_err(|_| "Binding is invalid.")?,
                }])
                .map_err(|e| e.to_string())?;
            Ok(())
        })?;
    refresh(a, app, key, epoch)
}

fn unbind_phrase(
    a: &mut Authority,
    app: &tauri::AppHandle,
    key: &DictationKey,
    epoch: u32,
) -> Result<(), String> {
    let (_, _, mapping_id) =
        phrase(a, key).ok_or("Invoke the exact saved phrase to remove its binding.")?;
    app.state::<crate::settings::SettingsState>()
        .with_vault(|vault| {
            if let Some(old) = vault
                .get_document(DocumentKind::CapabilityBinding, &mapping_id)
                .map_err(|e| e.to_string())?
            {
                vault
                    .apply_documents(&[DocumentChange::Delete {
                        kind: DocumentKind::CapabilityBinding,
                        id: mapping_id,
                        expected_revision: old.revision,
                    }])
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })?;
    if a.preparation.mode != PreparationMode::Off {
        refresh(a, app, key, epoch)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key() -> DictationKey {
        DictationKey {
            session_id: "fixture".into(),
            generation: 1,
            revision_id: 1,
        }
    }
    #[test]
    fn lifecycle_purge_drops_catalog_and_preview_and_returns_off() {
        let mut host = PreparationHost {
            mode: PreparationMode::AutoPrepare,
            ..Default::default()
        };
        host.initialize(&key());
        host.view.as_mut().unwrap().notice = "private metadata".into();
        host.clear();
        assert!(host.catalog.is_none() && host.view.is_none());
        assert_eq!(host.mode, PreparationMode::Off);
        host.initialize(&key());
        let view = host.view.unwrap();
        assert!(view.candidates.is_empty() && view.plan.is_none());
        assert!(!view.notice.contains("private"));
    }
    #[test]
    fn renderer_cannot_supply_draft_grammar_binding_or_run_authority() {
        let key = serde_json::to_value(key()).unwrap();
        for field in ["draft", "grammar", "phrase_version", "run", "scope"] {
            let mut payload = serde_json::json!({"kind":"choose","session":key,"capability_id":"id","arguments_json":"{}"});
            payload[field] = serde_json::json!("injected");
            assert!(serde_json::from_value::<PreparationCommand>(payload).is_err());
        }
    }
    #[test]
    fn blocked_validation_releases_authority_and_privacy_clear_rejects_late_completion() {
        let host = Arc::new(Mutex::new(PreparationHost::default()));
        let lease = host
            .lock()
            .unwrap()
            .reserve_scan(CancellationToken::new(), 7);
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let worker_host = host.clone();
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            // Filesystem work deliberately blocked without holding authority.
            release_rx.recv().unwrap();
            let _authority = worker_host.lock().unwrap();
            lease.current(7)
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        host.try_lock()
            .expect("scan must not hold session authority")
            .clear();
        release_tx.send(()).unwrap();
        assert!(
            !worker.join().unwrap(),
            "late validation must not authorize Copy"
        );
    }
    #[test]
    fn registry_changes_session_cancel_and_new_actions_reject_pending_validation_but_get_does_not()
    {
        let mut host = PreparationHost::default();
        host.initialize(&key());
        let session = CancellationToken::new();
        let lease = host.reserve_scan(session.clone(), 7);
        // The cheap Get path initializes the same session but reserves no new work.
        host.initialize(&key());
        assert!(lease.current(7));
        assert!(
            !lease.current(8),
            "source opt-in/selection/close epoch changes reject late work"
        );
        let next = host.reserve_scan(session.clone(), 7);
        assert!(!lease.current(7));
        assert!(next.current(7));
        session.cancel();
        assert!(!next.current(7));
    }
}
