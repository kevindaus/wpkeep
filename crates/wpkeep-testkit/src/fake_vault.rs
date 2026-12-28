use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
};

use async_trait::async_trait;
use wpkeep_core::contracts::{
    CredentialVault, ErrorCode, Result, SecretBytes, SiteId, UserAction, VaultStatus, WpKeepError,
};

/// Keeps keys in memory, and can pretend to be locked or missing.
pub struct FakeVault {
    status: Mutex<VaultStatus>,
    keys: Mutex<HashMap<SiteId, Vec<u8>>>,
}

impl Default for FakeVault {
    fn default() -> Self {
        Self {
            status: Mutex::new(VaultStatus::Ready),
            keys: Mutex::default(),
        }
    }
}

impl FakeVault {
    pub fn set_status(&self, status: VaultStatus) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }

    #[must_use]
    pub fn contains(&self, site: SiteId) -> bool {
        self.keys().contains_key(&site)
    }

    fn keys(&self) -> std::sync::MutexGuard<'_, HashMap<SiteId, Vec<u8>>> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check_status(&self) -> Result<()> {
        match *self.status.lock().unwrap_or_else(PoisonError::into_inner) {
            VaultStatus::Ready => Ok(()),
            VaultStatus::Locked => Err(WpKeepError::harmless(
                ErrorCode::VaultLocked,
                "The vault is locked.",
            )
            .with_action(UserAction::UnlockVault)),
            VaultStatus::Absent => Err(WpKeepError::harmless(
                ErrorCode::VaultUnavailable,
                "There is no vault.",
            )),
        }
    }
}

#[async_trait]
impl CredentialVault for FakeVault {
    async fn status(&self) -> VaultStatus {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn put(&self, site: SiteId, key: SecretBytes) -> Result<()> {
        self.check_status()?;
        self.keys().insert(site, key.expose().to_vec());
        Ok(())
    }

    async fn get(&self, site: SiteId) -> Result<SecretBytes> {
        self.check_status()?;
        self.keys()
            .get(&site)
            .map(|key| SecretBytes::new(key.clone()))
            .ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::CredentialNotFound,
                    "There is no key for this site.",
                )
            })
    }

    async fn delete(&self, site: SiteId) -> Result<()> {
        self.check_status()?;
        self.keys().remove(&site);
        Ok(())
    }
}
