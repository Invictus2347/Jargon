use crate::{Error, Result};
use serde::Serialize;
use std::sync::{Arc, Mutex};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeavyKind {
    Asr,
    Compose,
}
#[derive(Clone, Default)]
pub struct SharedInferenceGate(Arc<Mutex<Option<HeavyKind>>>);
pub struct InferenceLease {
    gate: SharedInferenceGate,
}
impl SharedInferenceGate {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn try_acquire(&self, kind: HeavyKind) -> Result<InferenceLease> {
        let mut current = self.0.lock().map_err(|_| Error::State)?;
        if current.is_some() {
            return Err(Error::HeavyInferenceBusy);
        }
        *current = Some(kind);
        Ok(InferenceLease { gate: self.clone() })
    }
    pub fn active(&self) -> Result<Option<HeavyKind>> {
        Ok(*self.0.lock().map_err(|_| Error::State)?)
    }
}
impl Drop for InferenceLease {
    fn drop(&mut self) {
        if let Ok(mut current) = self.gate.0.lock() {
            *current = None;
        }
    }
}
