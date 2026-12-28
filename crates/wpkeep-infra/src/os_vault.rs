use std::sync::Arc;

use async_trait::async_trait;
use keyring_core::{CredentialStore as KeyringStore, Entry, Error};
use wpkeep_core::contracts::{
    CredentialVault, ErrorCode, Result, SecretBytes, SiteId, UserAction, VaultStatus, WpKeepError,
};

/// Must match the app's identifier. Changing it orphans every saved key.
const SERVICE: &str = "app.wpkeep.desktop";
/// Never written. Asking for it shows whether the vault answers.
const STATUS_ENTRY: &str = "status-check";

/// Keychain on macOS, Credential Manager on Windows, and the Secret Service
/// on Linux.
pub struct OsVault {
    service: String,
}

impl Default for OsVault {
    fn default() -> Self {
        Self {
            service: SERVICE.to_owned(),
        }
    }
}

impl OsVault {
    /// Keeps a test's entries apart from the user's real ones.
    #[must_use]
    pub fn for_tests(name: &str) -> Self {
        Self {
            service: format!("{SERVICE}.test.{name}"),
        }
    }

    /// The system calls wait, and may show a prompt, so they run elsewhere.
    async fn with<T: Send + 'static>(
        &self,
        user: String,
        work: impl FnOnce(&Entry) -> keyring_core::Result<T> + Send + 'static,
    ) -> keyring_core::Result<T> {
        let service = self.service.clone();
        tokio::task::spawn_blocking(move || {
            let store: Arc<KeyringStore> = system_store()?;
            work(&Entry::new_in_store(&store, &service, &user)?)
        })
        .await
        .unwrap_or(Err(Error::NoDefaultStore))
    }
}

#[cfg(target_os = "macos")]
fn system_store() -> keyring_core::Result<Arc<KeyringStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}

#[cfg(windows)]
fn system_store() -> keyring_core::Result<Arc<KeyringStore>> {
    Ok(windows_native_keyring_store::Store::new()?)
}

#[cfg(target_os = "linux")]
fn system_store() -> keyring_core::Result<Arc<KeyringStore>> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}

/// A locked Secret Service still answers "no such entry", so looking for one
/// does not show that it is locked.
#[cfg(target_os = "linux")]
fn secret_service_problem() -> Option<VaultStatus> {
    use secret_service::{EncryptionType, Error, blocking::SecretService};

    let locked = SecretService::connect(EncryptionType::Dh)
        .and_then(|service| service.get_default_collection()?.is_locked());
    match locked {
        Ok(false) => None,
        // With no collection yet, the first save asks the user to create one.
        Ok(true) | Err(Error::Locked | Error::NoResult | Error::Prompt) => {
            Some(VaultStatus::Locked)
        }
        Err(_) => Some(VaultStatus::Absent),
    }
}

#[async_trait]
impl CredentialVault for OsVault {
    async fn status(&self) -> VaultStatus {
        #[cfg(target_os = "linux")]
        if let Some(problem) = tokio::task::spawn_blocking(secret_service_problem)
            .await
            .unwrap_or(Some(VaultStatus::Absent))
        {
            return problem;
        }
        match self.with(STATUS_ENTRY.to_owned(), Entry::get_secret).await {
            Ok(_) | Err(Error::NoEntry) => VaultStatus::Ready,
            Err(Error::NoStorageAccess(_)) => VaultStatus::Locked,
            Err(_) => VaultStatus::Absent,
        }
    }

    async fn put(&self, site: SiteId, key: SecretBytes) -> Result<()> {
        self.with(site.to_string(), move |entry| {
            entry.set_secret(key.expose())
        })
        .await
        .map_err(explain)
    }

    async fn get(&self, site: SiteId) -> Result<SecretBytes> {
        self.with(site.to_string(), Entry::get_secret)
            .await
            .map(SecretBytes::new)
            .map_err(explain)
    }

    async fn delete(&self, site: SiteId) -> Result<()> {
        match self.with(site.to_string(), Entry::delete_credential).await {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(error) => Err(explain(error)),
        }
    }
}

/// Never logs the error itself, because some kinds contain the secret.
fn explain(error: Error) -> WpKeepError {
    match error {
        Error::NoEntry => WpKeepError::harmless(
            ErrorCode::CredentialNotFound,
            "There is no saved key for this site.",
        ),
        Error::NoStorageAccess(_) => WpKeepError::harmless(
            ErrorCode::VaultLocked,
            "Unlock your computer's password store to continue.",
        )
        .with_action(UserAction::UnlockVault),
        _ => WpKeepError::harmless(
            ErrorCode::VaultUnavailable,
            "WPKeep can't use this computer's password store.",
        ),
    }
}
