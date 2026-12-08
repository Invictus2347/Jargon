//! Managed offline llama.cpp lifecycle. No renderer-provided URLs, processes or sockets.
mod catalog;
mod gate;
mod install;
mod meaning_models;
mod service;
mod worker;
pub use catalog::{ModelProfile, CATALOG, LARGE_ID, RUNTIME_VERSION, SMALL_ID};
pub use gate::{HeavyKind, InferenceLease, SharedInferenceGate};
pub use install::{InstallPhase, InstallProgress};
pub use jargon_local_endpoint::{
    CancellationToken, LocalPreparation, LocalResponse, PreparedLocal,
};
pub use meaning_models::{
    MeaningCommand, MeaningError, MeaningFile, MeaningModelState, MeaningModelStatus,
    MeaningProfile, MeaningService, MeaningSnapshot, MEANING_CATALOG, MEANING_LARGE_ID,
    MEANING_SMALL_ID,
};
use serde::Serialize;
pub use service::{
    BundledRewriteService, BundledSnapshot, ModelStatus, OperationStatus, ResourceReceipt,
};
use std::future::Future;
use std::time::Duration;
use tokio::time::Instant;
pub use worker::{is_worker_invocation, run_worker};
/// The level the on-device route composes at. High asks the model for labeled
/// additions copied verbatim into a second field; the bundled small models cannot
/// meet that contract, so every High proposal was rejected and the user got the
/// plain transcript back. They run High as Medium, which still names terms of art
/// and adds no scope. Remote and user-connected routes keep the selected level.
pub fn route_level(selected: jargon_compose::Level) -> jargon_compose::Level {
    match selected {
        jargon_compose::Level::High => jargon_compose::Level::Medium,
        other => other,
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", content = "detail", rename_all = "snake_case")]
pub enum Error {
    UnknownModel,
    UnsupportedPlatform,
    Busy,
    HeavyInferenceBusy,
    Cancelled,
    Timeout,
    NotInstalled,
    AlreadyInstalled,
    NoSelection,
    ModelInUse,
    Integrity,
    UnsafePath,
    DiskSpace,
    DiskFull,
    Download,
    State,
    Io,
    ChildCrashed,
    MemoryPressure,
    MemoryMonitorUnavailable,
    Endpoint(jargon_local_endpoint::EndpointError),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bundled rewrite: {self:?}")
    }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error() == Some(28) {
            Self::DiskFull
        } else {
            Self::Io
        }
    }
}
impl From<jargon_local_endpoint::EndpointError> for Error {
    fn from(e: jargon_local_endpoint::EndpointError) -> Self {
        Self::Endpoint(e)
    }
}
pub type Result<T> = std::result::Result<T, Error>;
pub(crate) fn check(cancel: &CancellationToken) -> Result<()> {
    if cancel.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
pub(crate) async fn run<T>(
    cancel: &CancellationToken,
    deadline: Instant,
    future: impl Future<Output = Result<T>>,
) -> Result<T> {
    check(cancel)?;
    // The token has no waker, so cancellation is polled beside the work.
    let cancelled = async {
        while !cancel.is_cancelled() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        biased;
        () = cancelled => Err(Error::Cancelled),
        result = tokio::time::timeout_at(deadline, future) => result.map_err(|_| Error::Timeout)?,
    }
}
#[cfg(test)]
mod tests;
