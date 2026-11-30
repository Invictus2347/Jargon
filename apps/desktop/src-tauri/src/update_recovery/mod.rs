//! Signed offline update transaction. No network checks or automatic installation.
mod crypto;
mod transaction;
pub use crypto::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
pub use transaction::*;
use ts_rs::TS;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdateError {
    Unavailable,
    InvalidManifest,
    WrongOrigin,
    Signature,
    Identity,
    Downgrade,
    IncompatibleSchema,
    HashMismatch,
    UnsafePath,
    TooLarge,
    DiskFull,
    Cancelled,
    Conflict,
    Io,
    RecoveryRequired,
    HelperRejected,
    StoreUnavailable,
}
impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::StoreUnavailable => "An encrypted store is locked or unavailable. Unlock Keychain and reopen settings before retrying; original data is preserved.",
            Self::Unavailable => "Automatic updates are not available in this build. Update by rebuilding from source.",
            Self::InvalidManifest => "The release manifest is invalid or unsupported.",
            Self::WrongOrigin => "This release is not from the fixed trusted Jargon release location.",
            Self::Signature => "The release signature is invalid, revoked or from an unknown key.",
            Self::Identity => "The app identity, version, Developer ID or notarization check failed.",
            Self::Downgrade => "The release would violate the build or rollback policy.",
            Self::IncompatibleSchema => "This build cannot safely read or migrate the encrypted vault schema.",
            Self::HashMismatch => "The staged app, artifact, checkpoint or active data changed. Nothing can be assumed safe to replace.",
            Self::UnsafePath => "A path, link, archive entry or file permission is unsafe for this transaction.",
            Self::TooLarge => "The update exceeds the declared bounded size.",
            Self::DiskFull => "Insufficient disk space. The installed app and vault are preserved; free space and stage again.",
            Self::Cancelled => "The update was cancelled before the next transaction step.",
            Self::Conflict => "The transaction or active app/data changed. Inspect recovery before retrying.",
            Self::Io => "A local update file could not be read or written. Inspect recovery; no unsigned bypass is available.",
            Self::RecoveryRequired => "The update was interrupted. Keep the checkpoint and use the explicit recovery action.",
            Self::HelperRejected => "The signed update helper or its receipt could not be verified. The app was not reported as updated.",
        })
    }
}
impl std::error::Error for UpdateError {}
impl From<std::io::Error> for UpdateError {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error() == Some(28) {
            Self::DiskFull
        } else {
            Self::Io
        }
    }
}
pub type Result<T> = std::result::Result<T, UpdateError>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Staged,
    Checkpointed,
    Applying,
    AwaitingHealth,
    Healthy,
    Recovering,
    RolledBack,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct UpdatePreview {
    pub token: String,
    pub version: String,
    #[ts(type = "number")]
    pub build: u64,
    pub phase: UpdatePhase,
    pub stores: Vec<StoreUpgrade>,
    #[ts(type = "number")]
    pub rollback_build: u64,
    pub signed_manifest: bool,
    pub app_identity_verified: bool,
    pub notice: String,
}
#[derive(Clone, Serialize, JsonSchema, TS)]
pub struct UpdateView {
    pub epoch: u32,
    pub qualified: bool,
    pub preview: Option<UpdatePreview>,
    pub notice: String,
}
#[derive(Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[ts(tag = "kind", rename_all = "snake_case")]
pub enum UpdateCommand {
    Get {},
    StageOffline {},
    PrepareCheckpoint { token: String },
    Apply { token: String },
    Recover { token: String },
    Cancel {},
}

#[cfg(test)]
mod tests;

mod native;
pub use native::*;

mod controller;
pub use controller::*;

mod backend;
pub use backend::*;

mod helper_process;
pub use helper_process::*;
