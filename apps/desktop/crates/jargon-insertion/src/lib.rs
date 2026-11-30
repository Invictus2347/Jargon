//! Native target proof and one-shot insertion. Root owns CommitDraft authority.
//! No proof, text, clipboard content or target digest is serialized or logged.
pub mod auto;
pub mod context_source;
pub mod destination;
mod native;
pub mod secure_sources;
pub mod selection_context;
pub mod thread_extract;
mod types;
pub mod window_context;
mod window_native;
pub use auto::{
    AppFocus, AutoDecision, AutoOutcome, ClipboardAfter, FieldProbe, FocusProbe, PasteReport,
    Receipt,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::{Duration, Instant},
};
pub use types::*;
use zeroize::Zeroizing;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_AGE: Duration = Duration::from_secs(15 * 60);
#[derive(Clone)]
struct TargetMetadata {
    adapter: AdapterId,
    version: String,
    os_build: String,
    selected: bool,
    direct: bool,
}
trait Target: Send {
    fn metadata(&self) -> TargetMetadata;
    fn selection_preview(&self) -> Result<SelectionPreview, Reason>;
    fn dispatch(
        &mut self,
        text: &str,
        intent: InsertIntent,
        focus: FocusIntent,
        strategy: Strategy,
        authorize: &mut dyn FnMut() -> bool,
    ) -> NativeResult;
}
trait ClipboardRecovery: Send {
    fn restore(&mut self, authorize: &mut dyn FnMut() -> bool) -> Result<(), Reason>;
}
trait Recovery: Send {
    fn restore(&mut self, original: &str, authorize: &mut dyn FnMut() -> bool) -> NativeResult;
}
struct NativeResult {
    outcome: Outcome,
    reason: Reason,
    restored: Option<bool>,
    clipboard_recovery: Option<Box<dyn ClipboardRecovery>>,
    recovery: Option<Box<dyn Recovery>>,
}
impl NativeResult {
    fn refused(reason: Reason) -> Self {
        Self {
            outcome: Outcome::NotInserted,
            reason,
            restored: None,
            clipboard_recovery: None,
            recovery: None,
        }
    }
}
trait Backend: Send + Sync {
    fn capture(&self, qualifications: &[Qualification]) -> Result<Box<dyn Target>, Reason>;
    fn permission(&self, request: bool) -> bool;
    fn copy(&self, text: &str) -> Result<(), Reason>;
    fn front_app(&self) -> Option<AppFocus> {
        None
    }
    fn probe(&self, _focus: &AppFocus) -> FocusProbe {
        FocusProbe::default()
    }
    /// Posts Cmd+V to the recorded app and reports whether it was read. Err means nothing was posted.
    fn paste(&self, _text: &str, _focus: &AppFocus) -> Result<PasteReport, Reason> {
        Err(Reason::NativeUnavailable)
    }
}
struct ProofState {
    native: Mutex<Option<Box<dyn Target>>>,
    metadata: TargetMetadata,
    fingerprint: [u8; 32],
    owner: [u8; 16],
    epoch: u64,
    created: Instant,
}
/// Opaque native object; callers cannot supply field/process/selection authority.
pub struct CapturedTarget {
    state: Arc<ProofState>,
    summary: DestinationSummary,
}
impl CapturedTarget {
    pub fn summary(&self) -> &DestinationSummary {
        &self.summary
    }
    pub fn fingerprint(&self) -> [u8; 32] {
        self.state.fingerprint
    }
    pub fn qualification_context(&self) -> QualificationContext {
        let meta = &self.state.metadata;
        QualificationContext {
            adapter: meta.adapter,
            app_version: meta.version.clone(),
            macos_build: meta.os_build.clone(),
            direct_supported: meta.direct,
        }
    }
}
/// Affine transaction: dispatch consumes it. Text is volatile and zeroized on drop.
pub struct PreparedInsertion {
    proof: Arc<ProofState>,
    text: Zeroizing<String>,
    hash: [u8; 32],
    intent: InsertIntent,
    focus: FocusIntent,
    strategy: Strategy,
}
impl PreparedInsertion {
    pub fn text_hash(&self) -> [u8; 32] {
        self.hash
    }
    pub fn target_fingerprint(&self) -> [u8; 32] {
        self.proof.fingerprint
    }
}
struct RecoveryState {
    native: Box<dyn Recovery>,
    epoch: u64,
    created: Instant,
    adapter: AdapterId,
    strategy: Strategy,
}
type ClipboardLeases = HashMap<String, (Instant, u64, Box<dyn ClipboardRecovery>)>;
struct Inner {
    backend: Box<dyn Backend>,
    identity: [u8; 16],
    qualifications: Vec<Qualification>,
    epoch: AtomicU64,
    transaction: Mutex<()>,
    proofs: Mutex<Vec<Weak<ProofState>>>,
    recoveries: Mutex<HashMap<String, RecoveryState>>,
    clipboards: Mutex<ClipboardLeases>,
    receipts: Mutex<HashMap<String, (Instant, InsertionReceipt)>>,
}
#[derive(Clone)]
pub struct InsertionBroker {
    inner: Arc<Inner>,
}
impl Default for InsertionBroker {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}
impl InsertionBroker {
    /// No production adapter is admitted by default. Records must come from reviewed native evidence.
    pub fn new(qualifications: Vec<Qualification>) -> Self {
        Self::with_backend(Box::new(native::NativeBackend), qualifications)
    }
    fn with_backend(backend: Box<dyn Backend>, qualifications: Vec<Qualification>) -> Self {
        Self {
            inner: Arc::new(Inner {
                backend,
                identity: *uuid::Uuid::new_v4().as_bytes(),
                qualifications,
                epoch: AtomicU64::new(1),
                transaction: Mutex::new(()),
                proofs: Mutex::new(Vec::new()),
                recoveries: Mutex::new(HashMap::new()),
                clipboards: Mutex::new(HashMap::new()),
                receipts: Mutex::new(HashMap::new()),
            }),
        }
    }
    pub fn permission_status(&self) -> bool {
        self.inner.backend.permission(false)
    }
    /// Root exposes this only for the user's explicit Enable Accessibility action.
    pub fn request_permission(&self) -> bool {
        self.inner.backend.permission(true)
    }
    pub fn capture_target(&self) -> Result<CapturedTarget, Reason> {
        if self.inner.qualifications.is_empty() {
            return Err(Reason::AdapterUnqualified);
        }
        let epoch = self.inner.epoch.load(Ordering::Acquire);
        let native = self.inner.backend.capture(&self.inner.qualifications)?;
        let metadata = native.metadata();
        if epoch != self.inner.epoch.load(Ordering::Acquire) {
            return Err(Reason::CancelledBeforeDispatch);
        }
        let strategy = self.qualify(&metadata);
        let summary = DestinationSummary {
            adapter: metadata.adapter,
            display_name: match metadata.adapter {
                AdapterId::TextEditPlainText => "TextEdit",
                AdapterId::SyntheticNativeField => "Synthetic native test field",
                AdapterId::Unsupported => "Current destination",
            },
            qualified: strategy.is_some(),
            selection_replacement_required: metadata.selected,
            reason: if strategy.is_some() {
                Reason::None
            } else {
                Reason::AdapterUnqualified
            },
        };
        let state = Arc::new(ProofState {
            native: Mutex::new(Some(native)),
            metadata,
            fingerprint: Sha256::digest(uuid::Uuid::new_v4().as_bytes()).into(),
            owner: self.inner.identity,
            epoch,
            created: Instant::now(),
        });
        let mut proofs = self
            .inner
            .proofs
            .lock()
            .map_err(|_| Reason::NativeUnavailable)?;
        if epoch != self.inner.epoch.load(Ordering::Acquire) {
            return Err(Reason::CancelledBeforeDispatch);
        }
        proofs.retain(|p| p.strong_count() > 0);
        if proofs.len() >= 64 {
            return Err(Reason::Busy);
        }
        proofs.push(Arc::downgrade(&state));
        Ok(CapturedTarget { state, summary })
    }
    /// Explicit replacement preview only; never feed this target-safety data to a model.
    pub fn selection_preview(&self, target: &CapturedTarget) -> Result<SelectionPreview, Reason> {
        self.current(&target.state)?;
        if self.qualify(&target.state.metadata).is_none() {
            return Err(Reason::AdapterUnqualified);
        }
        let native = target
            .state
            .native
            .lock()
            .map_err(|_| Reason::NativeUnavailable)?;
        native
            .as_ref()
            .ok_or(Reason::CancelledBeforeDispatch)?
            .selection_preview()
    }
    fn qualify(&self, meta: &TargetMetadata) -> Option<Strategy> {
        self.inner
            .qualifications
            .iter()
            .find(|q| {
                q.adapter == meta.adapter
                    && q.app_version == meta.version
                    && q.macos_build == meta.os_build
                    && !q.evidence_id.trim().is_empty()
                    && (q.strategy != Strategy::DirectAccessibility || meta.direct)
            })
            .map(|q| q.strategy)
    }
    fn current(&self, proof: &ProofState) -> Result<(), Reason> {
        if proof.owner != self.inner.identity {
            Err(Reason::AuthorizationRejected)
        } else if self.inner.epoch.load(Ordering::Acquire) != proof.epoch {
            Err(Reason::CancelledBeforeDispatch)
        } else if proof.created.elapsed() > MAX_AGE {
            Err(Reason::Expired)
        } else {
            Ok(())
        }
    }
    pub fn prepare(
        &self,
        target: &CapturedTarget,
        text: &str,
        intent: InsertIntent,
        focus: FocusIntent,
    ) -> Result<PreparedInsertion, Reason> {
        self.current(&target.state)?;
        validate_text(text)?;
        if target.state.metadata.selected && intent != InsertIntent::ReplaceSelectionExplicitly {
            return Err(Reason::SelectionRequiresConsent);
        }
        let strategy = self
            .qualify(&target.state.metadata)
            .ok_or(Reason::AdapterUnqualified)?;
        Ok(PreparedInsertion {
            proof: target.state.clone(),
            text: Zeroizing::new(text.into()),
            hash: Sha256::digest(text.as_bytes()).into(),
            intent,
            focus,
            strategy,
        })
    }
    /// Final authorization is called once, after native revalidation and immediately before output.
    /// Root must consume its single-use token and linearize Cancel at this callback.
    pub fn dispatch_once<F: FnOnce() -> AuthorizationDecision>(
        &self,
        prepared: PreparedInsertion,
        authorize: F,
    ) -> InsertionReceipt {
        let id = uuid::Uuid::new_v4().to_string();
        let adapter = prepared.proof.metadata.adapter;
        let strategy = prepared.strategy;
        let transaction = self.inner.transaction.try_lock();
        let result = (|| {
            self.current(&prepared.proof)?;
            let _transaction = transaction.as_ref().map_err(|_| Reason::Busy)?;
            if strategy == Strategy::ClipboardPaste {
                let mut leases = self
                    .inner
                    .clipboards
                    .lock()
                    .map_err(|_| Reason::NativeUnavailable)?;
                leases.retain(|_, (at, _, _)| at.elapsed() <= MAX_AGE);
                if !leases.is_empty() {
                    return Err(Reason::Busy);
                }
            }
            let mut native = prepared
                .proof
                .native
                .lock()
                .map_err(|_| Reason::NativeUnavailable)?;
            let native = native.as_mut().ok_or(Reason::CancelledBeforeDispatch)?;
            let mut authorize = Some(authorize);
            let mut decision = None;
            let epoch = prepared.proof.epoch;
            let mut final_guard = || {
                let choice = if self.inner.epoch.load(Ordering::Acquire) != epoch {
                    AuthorizationDecision::Cancelled
                } else if let Some(check) = authorize.take() {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(check))
                        .unwrap_or(AuthorizationDecision::Rejected)
                } else {
                    AuthorizationDecision::Rejected
                };
                let choice = if self.inner.epoch.load(Ordering::Acquire) != epoch {
                    AuthorizationDecision::Cancelled
                } else {
                    choice
                };
                decision = Some(choice);
                choice == AuthorizationDecision::Authorized
            };
            let mut result = native.dispatch(
                &prepared.text,
                prepared.intent,
                prepared.focus,
                strategy,
                &mut final_guard,
            );
            if result.outcome == Outcome::NotInserted {
                if decision == Some(AuthorizationDecision::Cancelled) {
                    result.reason = Reason::CancelledBeforeDispatch;
                } else if decision == Some(AuthorizationDecision::Rejected) {
                    result.reason = Reason::AuthorizationRejected;
                }
            }
            Ok(result)
        })()
        .unwrap_or_else(NativeResult::refused);
        if prepared.proof.epoch != self.inner.epoch.load(Ordering::Acquire) {
            if let Ok(mut native) = prepared.proof.native.try_lock() {
                native.take();
            }
        }
        self.finish(id, adapter, strategy, prepared.proof.epoch, result)
    }
    fn finish(
        &self,
        id: String,
        adapter: AdapterId,
        strategy: Strategy,
        epoch: u64,
        mut result: NativeResult,
    ) -> InsertionReceipt {
        let mut recovery_available = false;
        let mut clipboard_recovery_available = false;
        if let Ok(mut clipboards) = self.inner.clipboards.lock() {
            clipboards.retain(|_, (at, _, _)| at.elapsed() <= MAX_AGE);
            if epoch == self.inner.epoch.load(Ordering::Acquire) {
                if let Some(native) = result.clipboard_recovery.take() {
                    // The transaction lock and deferred-lease check admit at most one.
                    if clipboards.is_empty() {
                        clipboards.insert(id.clone(), (Instant::now(), epoch, native));
                        clipboard_recovery_available = true;
                    }
                }
            }
        }
        if let Ok(mut recoveries) = self.inner.recoveries.lock() {
            recoveries.retain(|_, recovery| recovery.created.elapsed() <= MAX_AGE);
            if result.outcome == Outcome::VerifiedInserted
                && epoch == self.inner.epoch.load(Ordering::Acquire)
            {
                if let Some(native) = result.recovery.take() {
                    if recoveries.len() >= 64 {
                        if let Some(old) = recoveries
                            .iter()
                            .min_by_key(|(_, value)| value.created)
                            .map(|(key, _)| key.clone())
                        {
                            recoveries.remove(&old);
                        }
                    }
                    recoveries.insert(
                        id.clone(),
                        RecoveryState {
                            native,
                            epoch,
                            created: Instant::now(),
                            adapter,
                            strategy,
                        },
                    );
                    recovery_available = true;
                }
            }
        }
        let mut receipt = InsertionReceipt {
            operation_id: id.clone(),
            outcome: result.outcome,
            reason: result.reason,
            adapter,
            strategy,
            verification: if result.outcome == Outcome::VerifiedInserted {
                Verification::Readback
            } else {
                Verification::None
            },
            clipboard_restored: result.restored,
            clipboard_recovery_available,
            original_recovery_available: recovery_available,
        };
        if let Ok(mut receipts) = self.inner.receipts.lock() {
            if epoch == self.inner.epoch.load(Ordering::Acquire) {
                receipts.retain(|_, (at, _)| at.elapsed() <= MAX_AGE);
                if receipts.len() >= 64 {
                    if let Some(old) = receipts
                        .iter()
                        .min_by_key(|(_, (at, _))| *at)
                        .map(|(id, _)| id.clone())
                    {
                        receipts.remove(&old);
                    }
                }
                receipts.insert(id, (Instant::now(), receipt.clone()));
            } else {
                receipt.clipboard_recovery_available = false;
                receipt.original_recovery_available = false;
            }
        }
        receipt
    }
    pub fn restore_original_once<F: FnOnce() -> AuthorizationDecision>(
        &self,
        receipt_id: &str,
        original: &str,
        authorize: F,
    ) -> InsertionReceipt {
        let id = uuid::Uuid::new_v4().to_string();
        let mut recovery = match self
            .inner
            .recoveries
            .lock()
            .ok()
            .and_then(|mut all| all.remove(receipt_id))
        {
            Some(value) => value,
            None => {
                return self.finish(
                    id,
                    AdapterId::Unsupported,
                    Strategy::DirectAccessibility,
                    self.inner.epoch.load(Ordering::Acquire),
                    NativeResult::refused(Reason::RecoveryUnavailable),
                )
            }
        };
        let result = (|| {
            validate_text(original)?;
            if recovery.created.elapsed() > MAX_AGE {
                return Err(Reason::Expired);
            }
            if recovery.epoch != self.inner.epoch.load(Ordering::Acquire) {
                return Err(Reason::CancelledBeforeDispatch);
            }
            let _transaction = self
                .inner
                .transaction
                .try_lock()
                .map_err(|_| Reason::Busy)?;
            let mut authorize = Some(authorize);
            let mut decision = None;
            let mut guard = || {
                let choice = if recovery.epoch != self.inner.epoch.load(Ordering::Acquire) {
                    AuthorizationDecision::Cancelled
                } else {
                    authorize
                        .take()
                        .map(|f| {
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
                                .unwrap_or(AuthorizationDecision::Rejected)
                        })
                        .unwrap_or(AuthorizationDecision::Rejected)
                };
                let choice = if recovery.epoch != self.inner.epoch.load(Ordering::Acquire) {
                    AuthorizationDecision::Cancelled
                } else {
                    choice
                };
                decision = Some(choice);
                choice == AuthorizationDecision::Authorized
            };
            let mut result = recovery.native.restore(original, &mut guard);
            result.recovery = None;
            if result.outcome == Outcome::NotInserted {
                if decision == Some(AuthorizationDecision::Cancelled) {
                    result.reason = Reason::CancelledBeforeDispatch;
                } else if decision == Some(AuthorizationDecision::Rejected) {
                    result.reason = Reason::AuthorizationRejected;
                }
            }
            Ok(result)
        })()
        .unwrap_or_else(NativeResult::refused);
        self.finish(
            id,
            recovery.adapter,
            recovery.strategy,
            recovery.epoch,
            result,
        )
    }
    /// Only explicit user confirmation upgrades an unknown receipt; it never grants recovery proof.
    pub fn confirm_inserted(&self, operation_id: &str) -> Result<InsertionReceipt, Reason> {
        let mut all = self
            .inner
            .receipts
            .lock()
            .map_err(|_| Reason::NativeUnavailable)?;
        let (at, receipt) = all.get_mut(operation_id).ok_or(Reason::Expired)?;
        if at.elapsed() > MAX_AGE {
            return Err(Reason::Expired);
        }
        if receipt.outcome != Outcome::AttemptedUnverified {
            return Err(Reason::AuthorizationRejected);
        }
        receipt.outcome = Outcome::VerifiedInserted;
        receipt.reason = Reason::None;
        receipt.verification = Verification::UserConfirmation;
        receipt.original_recovery_available = false;
        Ok(receipt.clone())
    }
    /// Explicit manual recovery only; ownership loss refuses restoration.
    /// macOS has no atomic pasteboard compare-and-swap: clipboard admission remains separate.
    pub fn restore_clipboard_once(&self, operation_id: &str) -> Result<InsertionReceipt, Reason> {
        self.restore_clipboard_authorized(operation_id, || AuthorizationDecision::Authorized)
    }
    /// Host authorization is rechecked at the native clipboard write boundary.
    pub fn restore_clipboard_authorized<F: FnOnce() -> AuthorizationDecision>(
        &self,
        operation_id: &str,
        authorize: F,
    ) -> Result<InsertionReceipt, Reason> {
        let _transaction = self
            .inner
            .transaction
            .try_lock()
            .map_err(|_| Reason::Busy)?;
        let (at, epoch, mut recovery) = self
            .inner
            .clipboards
            .lock()
            .map_err(|_| Reason::NativeUnavailable)?
            .remove(operation_id)
            .ok_or(Reason::RecoveryUnavailable)?;
        if at.elapsed() > MAX_AGE {
            return Err(Reason::Expired);
        }
        let mut authorize = Some(authorize);
        let restored = match recovery.restore(&mut || {
            if self.inner.epoch.load(Ordering::Acquire) != epoch {
                return false;
            }
            let approved = authorize.take().is_some_and(|check| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(check))
                    .unwrap_or(AuthorizationDecision::Rejected)
                    == AuthorizationDecision::Authorized
            });
            approved && self.inner.epoch.load(Ordering::Acquire) == epoch
        }) {
            Ok(()) => true,
            Err(Reason::ClipboardChanged) => false,
            Err(reason) => return Err(reason),
        };
        let mut receipts = self
            .inner
            .receipts
            .lock()
            .map_err(|_| Reason::NativeUnavailable)?;
        let (_, receipt) = receipts.get_mut(operation_id).ok_or(Reason::Expired)?;
        receipt.clipboard_restored = Some(restored);
        receipt.clipboard_recovery_available = false;
        Ok(receipt.clone())
    }
    /// The frontmost non-Jargon app, captured when recording starts.
    pub fn focused_app(&self) -> Option<AppFocus> {
        self.inner.backend.front_app()
    }
    /// Generic delivery for any focused field: paste, else copy, else keep for review.
    pub fn deliver(&self, recorded: Option<&AppFocus>, text: &str) -> AutoOutcome {
        self.deliver_with(recorded, text, auto::decide)
    }
    /// Command delivery: as `deliver`, but a focused element that is known not to
    /// take text gets the clipboard instead of a paste.
    pub fn deliver_into_field(&self, recorded: Option<&AppFocus>, text: &str) -> AutoOutcome {
        self.deliver_with(recorded, text, auto::decide_into_field)
    }
    fn deliver_with(
        &self,
        recorded: Option<&AppFocus>,
        text: &str,
        decide: fn(Option<&AppFocus>, &FocusProbe, &str) -> AutoDecision,
    ) -> AutoOutcome {
        let probe = recorded
            .map(|focus| self.inner.backend.probe(focus))
            .unwrap_or_default();
        let copy = |reason: Reason| match self.copy_explicit(text) {
            Ok(()) => AutoOutcome::Copied(reason),
            Err(_) => AutoOutcome::Kept(Some(reason)),
        };
        match (decide(recorded, &probe, text), recorded) {
            // Paste needs a recorded app; without one there is nowhere to paste, as `decide` says.
            (AutoDecision::Keep, _) | (AutoDecision::Paste, None) => AutoOutcome::Kept(None),
            (AutoDecision::Copy(reason), _) => copy(reason),
            (AutoDecision::Paste, Some(focus)) => {
                if validate_text(text).is_err() {
                    return copy(Reason::TextUnsupported);
                }
                let Ok(_transaction) = self.inner.transaction.try_lock() else {
                    return copy(Reason::Busy);
                };
                match self.inner.backend.paste(text, focus) {
                    Ok(report) => report.outcome(),
                    Err(reason) => copy(reason),
                }
            }
        }
    }
    pub fn copy_explicit(&self, text: &str) -> Result<(), Reason> {
        validate_text(text)?;
        self.inner.backend.copy(text)
    }
    /// Invalidates immediately. In-flight buffers release when their bounded native call returns.
    pub fn purge(&self) {
        self.inner.epoch.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut proofs) = self.inner.proofs.lock() {
            for proof in proofs.drain(..).filter_map(|p| p.upgrade()) {
                if let Ok(mut native) = proof.native.try_lock() {
                    native.take();
                }
            }
        }
        if let Ok(mut recovery) = self.inner.recoveries.lock() {
            recovery.clear();
        }
        if let Ok(mut clipboards) = self.inner.clipboards.lock() {
            clipboards.clear();
        }
        if let Ok(mut receipts) = self.inner.receipts.lock() {
            receipts.clear();
        }
    }
}
fn validate_text(text: &str) -> Result<(), Reason> {
    if text.is_empty() || text.len() > MAX_TEXT_BYTES || text.contains('\0') {
        Err(Reason::TextUnsupported)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;

/// Runs isolated named-pasteboard checks on the process main thread. Never touches the general clipboard.
#[cfg(all(target_os = "macos", feature = "native-fixture"))]
pub fn native_fixture_clipboard_checks() -> [bool; 5] {
    extern "C" {
        fn jargon_insertion_fixture_clipboard(scenario: i32) -> bool;
    }
    std::array::from_fn(|index| unsafe { jargon_insertion_fixture_clipboard(index as i32) })
}

/// Read-receipt promise checks on named pasteboards, main thread only. `executable` is
/// re-run as the reader in the cross-process check (see `native_fixture_read`).
#[cfg(all(target_os = "macos", feature = "native-fixture"))]
pub fn native_fixture_promise_checks(executable: &std::ffi::CStr) -> [bool; 6] {
    extern "C" {
        fn jargon_insertion_fixture_promise(scenario: i32, path: *const std::ffi::c_char) -> bool;
    }
    std::array::from_fn(|index| unsafe {
        jargon_insertion_fixture_promise(index as i32, executable.as_ptr())
    })
}
/// Reads a named pasteboard the way a paste target does; true when it got the fixture text.
#[cfg(all(target_os = "macos", feature = "native-fixture"))]
pub fn native_fixture_read(pasteboard: &std::ffi::CStr) -> bool {
    extern "C" {
        fn jargon_insertion_fixture_read(name: *const std::ffi::c_char) -> bool;
    }
    unsafe { jargon_insertion_fixture_read(pasteboard.as_ptr()) }
}
