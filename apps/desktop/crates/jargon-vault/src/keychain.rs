use crate::{VaultError, VaultResult};
use zeroize::Zeroizing;

/// The key has no Serialize or byte-export API and Debug is always redacted.
#[derive(Clone)]
pub struct VaultKey(pub(crate) Zeroizing<[u8; 32]>);
impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultKey([REDACTED])")
    }
}
impl VaultKey {
    pub(crate) fn random() -> VaultResult<Self> {
        let mut bytes = Zeroizing::new([0_u8; 32]);
        getrandom::fill(bytes.as_mut()).map_err(|_| VaultError::RandomUnavailable)?;
        Ok(Self(bytes))
    }
}
/// Native seam for platform key access. Production uses KeychainStore. Keys must
/// never be persisted elsewhere; injected stores are reserved for isolated tests.
pub trait KeyStore {
    fn load(&self, profile_id: &str) -> VaultResult<Option<VaultKey>>;
    /// Must fail if the profile already exists; never replace an existing key.
    fn insert(&self, profile_id: &str, key: &VaultKey) -> VaultResult<()>;
}

/// macOS file-based keychain ACLs trust the creating app by its *designated
/// requirement*. A stable signing identity (same bundle id and certificate)
/// keeps one "Always Allow" valid across rebuilds and updates; an ad-hoc build's
/// requirement is its cdhash, so it changes every build and re-prompts. After a
/// signing change, the first read prompts once; "Always Allow" is the migration.
/// Nothing here deletes or re-creates an existing item. The data-protection
/// keychain (kSecUseDataProtectionKeychain) would avoid ACL prompts entirely
/// but needs a provisioning-profile entitlement this app does not ship with.
pub struct KeychainStore {
    service: String,
}
impl KeychainStore {
    /// Use the app's dedicated vault service, separate from provider credentials.
    pub fn new(service: impl Into<String>) -> VaultResult<Self> {
        let service = service.into();
        if service.is_empty() || service.len() > 128 || service.contains('\0') {
            return Err(VaultError::InvalidInput);
        }
        Ok(Self { service })
    }
}
#[cfg(target_os = "macos")]
fn keychain_error(error: security_framework::base::Error) -> VaultError {
    match error.code() {
        -25299 => VaultError::KeyAlreadyExists,
        -25308 | -25293 | -128 => VaultError::KeychainLockedOrDenied,
        code => VaultError::KeychainUnavailable(code),
    }
}
#[cfg(target_os = "macos")]
impl KeyStore for KeychainStore {
    fn load(&self, profile_id: &str) -> VaultResult<Option<VaultKey>> {
        crate::validate_id(profile_id)?;
        match security_framework::passwords::get_generic_password(&self.service, profile_id) {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                if bytes.len() != 32 {
                    return Err(VaultError::InvalidKey);
                }
                let mut key = Zeroizing::new([0_u8; 32]);
                key.copy_from_slice(&bytes);
                Ok(Some(VaultKey(key)))
            }
            Err(error) if error.code() == -25300 => Ok(None),
            Err(error) => Err(keychain_error(error)),
        }
    }
    fn insert(&self, profile_id: &str, key: &VaultKey) -> VaultResult<()> {
        crate::validate_id(profile_id)?;
        // The legacy add API provides atomic add-only semantics. The modern
        // set_generic_password helper upserts and could replace a live vault key.
        let keychain = security_framework::os::macos::keychain::SecKeychain::default()
            .map_err(keychain_error)?;
        keychain
            .add_generic_password(&self.service, profile_id, key.0.as_ref())
            .map(|_| ())
            .map_err(keychain_error)
    }
}
#[cfg(not(target_os = "macos"))]
impl KeyStore for KeychainStore {
    fn load(&self, _: &str) -> VaultResult<Option<VaultKey>> {
        Err(VaultError::UnsupportedPlatform)
    }
    fn insert(&self, _: &str, _: &VaultKey) -> VaultResult<()> {
        Err(VaultError::UnsupportedPlatform)
    }
}
