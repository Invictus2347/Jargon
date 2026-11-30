//! One-use native Run authority for one reviewed read-only Codex skill.
use crate::dictation::DictationKey;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use ts_rs::TS;
use zeroize::{Zeroize, Zeroizing};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum InvocationPhase {
    Prepared,
    Checking,
    Submitted,
    AwaitingApproval,
    Completed,
    Failed,
    CancelledBeforeDispatch,
    Cancelled,
    OutcomeUnknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum InvocationError {
    InvalidPlan,
    StaleAuthority,
    AlreadyConsumed,
    Unavailable,
    AccountChanged,
    CapabilityChanged,
    PolicyChanged,
    Transport,
    Protocol,
    Deadline,
    ApprovalDenied,
    Cancelled,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct InvocationApproval {
    pub request_id: String,
    pub thread_id: String,
    pub turn_id: String,
    pub command: String,
    pub cwd: String,
    pub reason: String,
    pub can_approve: bool,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct InvocationReceipt {
    pub operation_id: String,
    pub plan_id: String,
    pub phase: InvocationPhase,
    pub thread_id: Option<String>,
    pub turn_id: Option<String>,
    pub approval: Option<InvocationApproval>,
    pub error: Option<InvocationError>,
    pub output: Option<String>,
    pub notice: String,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct InvocationReview {
    pub plan_id: String,
    pub session: DictationKey,
    pub skill_name: String,
    pub project: String,
    pub account: String,
    pub request: String,
    pub scope: String,
    pub expires_in_ms: u32,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct InvocationView {
    pub review: Option<InvocationReview>,
    pub receipt: Option<InvocationReceipt>,
}
#[derive(Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum InvocationCommand {
    Get {
        session: DictationKey,
    },
    Run {
        session: DictationKey,
        plan_id: String,
    },
    Cancel {
        session: DictationKey,
        operation_id: String,
    },
    Approval {
        session: DictationKey,
        operation_id: String,
        request_id: String,
        approve: bool,
    },
}
pub fn decode_invocation_command(payload: &str) -> Result<InvocationCommand, InvocationError> {
    crate::json_payload::decode_bounded(
        payload,
        4096,
        InvocationError::InvalidPlan,
        InvocationError::InvalidPlan,
    )
}
/// Created by reviewed native registry/setup, never accepted from a renderer/model payload.
#[derive(Clone)]
pub struct CodexAdmission {
    pub executable: PathBuf,
    pub executable_sha256: String,
    pub version: String,
    pub model_provider: String,
    pub model: String,
    /// Catalog provenance only; execution cwd is isolated_home.
    pub project: PathBuf,
    pub isolated_home: PathBuf,
    pub isolated_config_sha256: String,
    pub effective_config_sha256: String,
    pub skill_path: PathBuf,
    pub skill_name: String,
    pub skill_sha256: String,
    pub descriptor_sha256: String,
    pub account_sha256: String,
    pub account_label: String,
    pub policy_revision: u32,
    pub capability_revision: u32,
    pub read_only_review_reference: String,
}
pub struct InvocationPlan {
    pub(crate) id: String,
    pub(crate) session: DictationKey,
    pub(crate) admission: CodexAdmission,
    pub(crate) request: Zeroizing<String>,
    pub(crate) created: Instant,
    pub(crate) binding: String,
}
impl InvocationPlan {
    pub fn reviewed(
        session: DictationKey,
        admission: CodexAdmission,
        request: String,
    ) -> Result<Self, InvocationError> {
        if request.trim().is_empty()
            || request.len() > 16384
            || request.contains('\0')
            || request.contains('$')
            || request.contains('@')
            || request.lines().any(|l| l.trim_start().starts_with('/'))
            || admission.model.is_empty()
            || admission.model.len() > 128
            || admission.model_provider != "openai"
            || admission.model_provider.len() > 128
            || !admission.executable.is_absolute()
            || !admission.isolated_home.is_absolute()
            || !admission.project.is_absolute()
            || !admission.skill_path.is_absolute()
            || admission.version != "0.153.4"
            || admission.skill_name.is_empty()
            || admission.skill_name.len() > 64
            || !admission
                .skill_name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || admission.policy_revision == 0
            || admission.capability_revision == 0
            || admission.read_only_review_reference.trim().is_empty()
        {
            return Err(InvocationError::InvalidPlan);
        }
        for hash in [
            &admission.executable_sha256,
            &admission.skill_sha256,
            &admission.descriptor_sha256,
            &admission.account_sha256,
            &admission.isolated_config_sha256,
            &admission.effective_config_sha256,
        ] {
            if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(InvocationError::InvalidPlan);
            }
        }
        let bound = serde_json::json!({
            "session": session,
            "request": request,
            "executable": admission.executable,
            "executable_hash": admission.executable_sha256,
            "model": admission.model,
            "model_provider": admission.model_provider,
            "project": admission.project,
            "isolated_home": admission.isolated_home,
            "isolated_config": admission.isolated_config_sha256,
            "effective_config": admission.effective_config_sha256,
            "skill": admission.skill_path,
            "skill_hash": admission.skill_sha256,
            "descriptor": admission.descriptor_sha256,
            "account": admission.account_sha256,
            "policy": admission.policy_revision,
            "capability": admission.capability_revision,
        });
        let binding = hex(serde_json::to_vec(&bound).map_err(|_| InvocationError::InvalidPlan)?);
        Ok(Self {
            id: uuid::Uuid::new_v4().to_string(),
            session,
            admission,
            request: Zeroizing::new(request),
            created: Instant::now(),
            binding,
        })
    }
    fn view(&self) -> InvocationReview {
        let (provider, model) = (&self.admission.model_provider, &self.admission.model);
        InvocationReview {
            plan_id: self.id.clone(),
            session: self.session.clone(),
            skill_name: self.admission.skill_name.clone(),
            project: self.admission.project.display().to_string(),
            account: self.admission.account_label.clone(),
            request: self.request.to_string(),
            scope: format!("Self-contained skill using {provider}/{model} in an isolated Codex profile. The original project is catalog provenance only. Task tools are read-only and approvals are denied; filesystem reads are not confined to the working directory. Codex receives the reviewed request and copied skill; provider usage may apply."),
            expires_in_ms: Duration::from_secs(300)
                .saturating_sub(self.created.elapsed())
                .as_millis() as u32,
        }
    }
}
pub(crate) fn hex(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
pub(crate) struct Live {
    pub receipt: InvocationReceipt,
    pub decision: Option<(String, bool)>,
}
pub struct InvocationControl {
    pub(crate) cancel: AtomicBool,
    pub(crate) live: Mutex<Live>,
}
impl InvocationControl {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }
    pub(crate) fn update(
        &self,
        phase: InvocationPhase,
        error: Option<InvocationError>,
        notice: &str,
    ) {
        if let Ok(mut live) = self.live.lock() {
            live.receipt.phase = phase;
            live.receipt.error = error;
            live.receipt.notice = notice.into();
            if phase != InvocationPhase::AwaitingApproval {
                live.receipt.approval = None;
            }
        }
    }
}
pub struct InvocationWork {
    pub(crate) plan: InvocationPlan,
    pub(crate) control: Arc<InvocationControl>,
}
impl InvocationWork {
    pub fn run(self) -> Option<InvocationReceipt> {
        let control = self.control;
        crate::invocation_codex::execute(self.plan, control.clone());
        control.live.lock().ok().map(|live| live.receipt.clone())
    }
}
#[derive(Default)]
pub struct InvocationBroker {
    plan: Option<InvocationPlan>,
    control: Option<Arc<InvocationControl>>,
    session: Option<DictationKey>,
    consumed: std::collections::HashSet<String>,
}
impl Drop for InvocationBroker {
    fn drop(&mut self) {
        self.revoke();
    }
}
impl InvocationBroker {
    pub fn prepare(&mut self, plan: InvocationPlan) -> Result<InvocationView, InvocationError> {
        if self.consumed.contains(&plan.binding) || self.consumed.len() >= 128 {
            return Err(InvocationError::AlreadyConsumed);
        }
        if self.control.as_ref().is_some_and(|c| {
            c.live.lock().is_ok_and(|l| {
                matches!(
                    l.receipt.phase,
                    InvocationPhase::Checking
                        | InvocationPhase::Submitted
                        | InvocationPhase::AwaitingApproval
                )
            })
        }) {
            return Err(InvocationError::AlreadyConsumed);
        }
        self.revoke();
        self.session = Some(plan.session.clone());
        self.plan = Some(plan);
        Ok(self.view())
    }
    /// Only explicit Run calls this. Consume authority before any process or transport effect.
    pub fn begin_run(
        &mut self,
        current: &DictationKey,
        plan_id: &str,
        policy_revision: u32,
    ) -> Result<InvocationWork, InvocationError> {
        let p = self.plan.as_ref().ok_or(InvocationError::AlreadyConsumed)?;
        if &p.session != current
            || p.id != plan_id
            || p.created.elapsed() > Duration::from_secs(300)
            || p.admission.policy_revision != policy_revision
        {
            return Err(InvocationError::StaleAuthority);
        }
        if !self.consumed.insert(p.binding.clone()) {
            return Err(InvocationError::AlreadyConsumed);
        }
        let plan = self.plan.take().ok_or(InvocationError::AlreadyConsumed)?;
        let control = Arc::new(InvocationControl {
            cancel: AtomicBool::new(false),
            live: Mutex::new(Live {
                receipt: InvocationReceipt {
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    plan_id: plan.id.clone(),
                    phase: InvocationPhase::Checking,
                    thread_id: None,
                    turn_id: None,
                    approval: None,
                    error: None,
                    output: None,
                    notice: "Revalidating the reviewed destination. Nothing submitted yet.".into(),
                },
                decision: None,
            }),
        });
        self.control = Some(control.clone());
        Ok(InvocationWork { plan, control })
    }
    pub fn view(&self) -> InvocationView {
        InvocationView {
            review: self.plan.as_ref().map(InvocationPlan::view),
            receipt: self
                .control
                .as_ref()
                .and_then(|c| c.live.lock().ok().map(|l| l.receipt.clone())),
        }
    }
    pub fn cancel(
        &mut self,
        current: &DictationKey,
        operation_id: &str,
    ) -> Result<(), InvocationError> {
        let c = self.current(current, operation_id)?;
        c.cancel();
        Ok(())
    }
    pub fn decide(
        &mut self,
        current: &DictationKey,
        operation_id: &str,
        request_id: &str,
        approve: bool,
    ) -> Result<(), InvocationError> {
        let c = self.current(current, operation_id)?;
        let mut live = c.live.lock().map_err(|_| InvocationError::Unavailable)?;
        let approval = live
            .receipt
            .approval
            .as_ref()
            .ok_or(InvocationError::StaleAuthority)?;
        if live.receipt.phase != InvocationPhase::AwaitingApproval
            || approval.request_id != request_id
            || live.decision.is_some()
            || approve && !approval.can_approve
            || c.cancel.load(Ordering::Acquire)
        {
            return Err(InvocationError::StaleAuthority);
        }
        live.decision = Some((request_id.to_owned(), approve));
        Ok(())
    }
    fn current(
        &self,
        current: &DictationKey,
        operation_id: &str,
    ) -> Result<&Arc<InvocationControl>, InvocationError> {
        if self.session.as_ref() != Some(current) {
            return Err(InvocationError::StaleAuthority);
        }
        let c = self.control.as_ref().ok_or(InvocationError::Unavailable)?;
        if c.live
            .lock()
            .map_err(|_| InvocationError::Unavailable)?
            .receipt
            .operation_id
            != operation_id
        {
            return Err(InvocationError::StaleAuthority);
        }
        Ok(c)
    }
    pub fn revoke(&mut self) {
        if let Some(c) = &self.control {
            c.cancel();
            if let Ok(mut live) = c.live.lock() {
                if let Some(text) = live.receipt.output.as_mut() {
                    text.zeroize()
                }
                live.receipt.output = None;
                live.receipt.approval = None;
                live.decision = None;
            }
        }
        self.plan = None;
    }
}
