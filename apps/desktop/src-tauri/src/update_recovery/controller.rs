//! Synchronous IPC admission before worker dispatch. Production starts unavailable.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
/// Native implementation owns fixed import/install paths, all-store locks and helper
/// identity. It must never take paths, trust keys, schema facts or health from IPC.
pub trait UpdateBackend: Send {
    fn qualified(&self) -> bool;
    fn preview(&self) -> Option<UpdatePreview>;
    fn startup_health(&mut self) -> Result<()> {
        Ok(())
    }
    fn execute(&mut self, command: &UpdateCommand, cancel: &AtomicBool) -> Result<()>;
}
pub struct UnavailableUpdateBackend;
impl UpdateBackend for UnavailableUpdateBackend {
    fn qualified(&self) -> bool {
        false
    }
    fn preview(&self) -> Option<UpdatePreview> {
        None
    }
    fn execute(&mut self, command: &UpdateCommand, _: &AtomicBool) -> Result<()> {
        if matches!(command, UpdateCommand::Cancel {}) {
            Ok(())
        } else {
            Err(UpdateError::Unavailable)
        }
    }
}
struct Admission {
    handoff: bool,
    epoch: u32,
    cancel: Arc<AtomicBool>,
}
pub struct UpdateAdmission {
    epoch: u32,
    cancel: Arc<AtomicBool>,
    command: UpdateCommand,
}
pub struct UpdateController {
    admission: Mutex<Admission>,
    backend: Mutex<Box<dyn UpdateBackend>>,
}
impl Default for UpdateController {
    fn default() -> Self {
        Self::new(Box::new(UnavailableUpdateBackend))
    }
}
impl UpdateController {
    pub fn new(backend: Box<dyn UpdateBackend>) -> Self {
        Self {
            admission: Mutex::new(Admission {
                handoff: false,
                epoch: 0,
                cancel: Arc::new(AtomicBool::new(false)),
            }),
            backend: Mutex::new(backend),
        }
    }
    pub fn get(&self) -> Result<UpdateView> {
        let b = self.backend.lock().map_err(|_| UpdateError::Conflict)?;
        let a = self.admission.lock().map_err(|_| UpdateError::Conflict)?;
        let notice = if b.qualified() {
            "Updates are explicit. Stage a signed release, prepare both encrypted stores, then Apply."
        } else {
            "Automatic updates are not available in this build. Update by rebuilding from source."
        };
        Ok(UpdateView {
            epoch: a.epoch,
            qualified: b.qualified(),
            preview: b.preview(),
            notice: notice.into(),
        })
    }
    /// Call on the IPC thread, never inside a queued worker. New requests revoke
    /// prior workers even before they obtain the backend mutex.
    pub fn admit(&self, expected_epoch: u32, command: UpdateCommand) -> Result<UpdateAdmission> {
        let mut a = self.admission.lock().map_err(|_| UpdateError::Conflict)?;
        if a.handoff {
            return Err(UpdateError::RecoveryRequired);
        }
        // Cancel captures current authority under this mutex. A running worker
        // has not returned its successor epoch to the renderer yet. Cancellation
        // is an explicit revoke, never permission to perform a stale mutation.
        if !matches!(command, UpdateCommand::Cancel {}) && a.epoch != expected_epoch {
            return Err(UpdateError::Conflict);
        }
        a.cancel.store(true, Ordering::Release);
        a.epoch = a.epoch.checked_add(1).ok_or(UpdateError::Conflict)?;
        a.cancel = Arc::new(AtomicBool::new(false));
        a.handoff = matches!(
            command,
            UpdateCommand::Apply { .. } | UpdateCommand::Recover { .. }
        );
        Ok(UpdateAdmission {
            epoch: a.epoch,
            cancel: a.cancel.clone(),
            command,
        })
    }
    /// Privacy cancellation must never acquire the backend lock or interrupt an
    /// admitted replacement handoff while the parent exits.
    pub fn cancel_preparation(&self) -> Result<Option<UpdateAdmission>> {
        let mut a = self.admission.lock().map_err(|_| UpdateError::Conflict)?;
        if a.handoff {
            return Ok(None);
        }
        a.cancel.store(true, Ordering::Release);
        a.epoch = a.epoch.checked_add(1).ok_or(UpdateError::Conflict)?;
        a.cancel = Arc::new(AtomicBool::new(false));
        Ok(Some(UpdateAdmission {
            epoch: a.epoch,
            cancel: a.cancel.clone(),
            command: UpdateCommand::Cancel {},
        }))
    }
    pub fn startup_health(&self) -> Result<()> {
        self.backend
            .lock()
            .map_err(|_| UpdateError::Conflict)?
            .startup_health()
    }
    pub fn execute(&self, admitted: UpdateAdmission) -> Result<UpdateView> {
        let epoch = admitted.epoch;
        let result = self.execute_inner(admitted);
        if let Ok(mut a) = self.admission.lock() {
            if a.epoch == epoch {
                a.handoff = false;
            }
        }
        result
    }
    fn execute_inner(&self, admitted: UpdateAdmission) -> Result<UpdateView> {
        check_cancel(&admitted.cancel)?;
        if !matches!(admitted.command, UpdateCommand::Get {}) {
            let mut backend = self.backend.lock().map_err(|_| UpdateError::Conflict)?;
            // Admission remains independent from this mutex, so Cancel can revoke
            // workers during a bounded copy/checkpoint without waiting for I/O.
            check_cancel(&admitted.cancel)?;
            backend.execute(&admitted.command, &admitted.cancel)?;
        }
        check_cancel(&admitted.cancel)?;
        let view = self.get()?;
        if view.epoch != admitted.epoch {
            return Err(UpdateError::Cancelled);
        }
        Ok(view)
    }
}
