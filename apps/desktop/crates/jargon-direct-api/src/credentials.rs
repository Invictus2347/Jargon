use crate::{Error, ErrorCode, Result};
use zeroize::Zeroizing;
pub struct ApiKey(pub(crate) Zeroizing<String>);
impl ApiKey {
    pub fn new(value: String) -> Result<Self> {
        let value = Zeroizing::new(value);
        if value.len() < 8
            || value.len() > 4096
            || !value.bytes().all(|b| (0x21..=0x7e).contains(&b))
        {
            return Err(Error::before(ErrorCode::InvalidCredential));
        }
        Ok(Self(value))
    }
}
impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey([REDACTED])")
    }
}
/// Only the native service has access. Test stores never enter production constructors.
pub(crate) trait CredentialStore: Send + Sync {
    fn load(&self, account: &str) -> Result<Option<ApiKey>>;
    fn set(&self, account: &str, key: &ApiKey) -> Result<()>;
    fn delete(&self, account: &str) -> Result<()>;
    /// Whether a key is stored, without reading it. The macOS Keychain answers from the
    /// item's attributes alone, which never raises an access prompt; a store that cannot
    /// tell without reading falls back to a read.
    fn exists(&self, account: &str) -> Result<bool> {
        Ok(self.load(account)?.is_some())
    }
}
/// The macOS Keychain, one generic-password service per provider and one account per profile.
pub(crate) struct Keychain {
    service: String,
}
impl Keychain {
    pub(crate) fn new(service: &str) -> Self {
        Self {
            service: service.into(),
        }
    }
    #[cfg(test)]
    pub(crate) fn dedicated_test(service: String) -> Self {
        assert!(service.starts_with("com.jargon.test."));
        Self { service }
    }
}
#[cfg(target_os = "macos")]
fn map(error: security_framework::base::Error) -> Error {
    Error::before(match error.code() {
        -25308 | -25293 | -128 => ErrorCode::KeychainLockedOrDenied,
        _ => ErrorCode::KeychainUnavailable,
    })
}
impl CredentialStore for Keychain {
    fn load(&self, account: &str) -> Result<Option<ApiKey>> {
        #[cfg(target_os = "macos")]
        {
            match security_framework::passwords::get_generic_password(&self.service, account) {
                Ok(bytes) => {
                    let bytes = Zeroizing::new(bytes);
                    let value = std::str::from_utf8(&bytes)
                        .map_err(|_| Error::before(ErrorCode::InvalidCredential))?;
                    Ok(Some(ApiKey::new(value.to_owned())?))
                }
                Err(e) if e.code() == -25300 => Ok(None),
                Err(e) => Err(map(e)),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = account;
            Err(Error::before(ErrorCode::UnsupportedPlatform))
        }
    }
    fn exists(&self, account: &str) -> Result<bool> {
        #[cfg(target_os = "macos")]
        {
            use security_framework::item::{ItemClass, ItemSearchOptions, Limit};
            match ItemSearchOptions::new()
                .class(ItemClass::generic_password())
                .service(&self.service)
                .account(account)
                .limit(Limit::Max(1))
                .load_attributes(true)
                .search()
            {
                Ok(found) => Ok(!found.is_empty()),
                Err(e) if e.code() == -25300 => Ok(false),
                Err(e) => Err(map(e)),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = account;
            Err(Error::before(ErrorCode::UnsupportedPlatform))
        }
    }
    fn set(&self, account: &str, key: &ApiKey) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            security_framework::passwords::set_generic_password(
                &self.service,
                account,
                key.0.as_bytes(),
            )
            .map_err(map)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (account, key);
            Err(Error::before(ErrorCode::UnsupportedPlatform))
        }
    }
    fn delete(&self, account: &str) -> Result<()> {
        #[cfg(target_os = "macos")]
        {
            match security_framework::passwords::delete_generic_password(&self.service, account) {
                Ok(()) => Ok(()),
                Err(e) if e.code() == -25300 => Ok(()),
                Err(e) => Err(map(e)),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = account;
            Err(Error::before(ErrorCode::UnsupportedPlatform))
        }
    }
}
