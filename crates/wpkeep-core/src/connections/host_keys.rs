use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use crate::contracts::{
    ErrorCode, HostKey, HostKeyStore, Result, ServerAddress, UserAction, WpKeepError,
};

/// Decides whether an SSH server is the one it was before.
///
/// Nothing is trusted silently. A key that the user has not accepted stops the
/// connection, and is held here until the user looks at it.
pub struct HostKeys {
    store: Arc<dyn HostKeyStore>,
    offered: Mutex<HashMap<ServerAddress, HostKey>>,
}

impl HostKeys {
    #[must_use]
    pub fn new(store: Arc<dyn HostKeyStore>) -> Self {
        Self {
            store,
            offered: Mutex::default(),
        }
    }

    /// The key that the user accepted for this server.
    pub async fn trusted(&self, server: &ServerAddress) -> Result<Option<HostKey>> {
        self.store.trusted_key(server).await
    }

    /// Allows a connection only if this is the accepted key.
    pub async fn check(&self, server: &ServerAddress, key: HostKey) -> Result<()> {
        let trusted = self.trusted(server).await?;
        if trusted.as_ref().is_some_and(|known| known.key == key.key) {
            self.offered().remove(server);
            return Ok(());
        }
        tracing::warn!(known = trusted.is_some(), "a server key needs the user");
        self.offered().insert(server.clone(), key);
        let (code, message) = if trusted.is_some() {
            (
                ErrorCode::HostKeyChanged,
                "The server's identity has changed. Don't continue unless you expected this.",
            )
        } else {
            (
                ErrorCode::HostKeyUnknown,
                "WPKeep hasn't connected to this server before. Check its fingerprint first.",
            )
        };
        Err(WpKeepError::harmless(code, message).with_action(UserAction::ConfirmHostKey))
    }

    /// The key that waits for the user, if any.
    #[must_use]
    pub fn waiting(&self, server: &ServerAddress) -> Option<HostKey> {
        self.offered().get(server).cloned()
    }

    /// Trusts the waiting key. The caller names the fingerprint that the user
    /// saw, so a key that arrived later is never accepted by mistake.
    pub async fn accept(&self, server: &ServerAddress, fingerprint: &str) -> Result<()> {
        let key = self
            .waiting(server)
            .filter(|key| key.fingerprint == fingerprint)
            .ok_or_else(|| {
                WpKeepError::harmless(
                    ErrorCode::InvalidInput,
                    "The server's fingerprint is no longer the one shown. Test the connection again.",
                )
            })?;
        self.store.trust_key(server, &key).await?;
        let mut offered = self.offered();
        if offered.get(server) == Some(&key) {
            offered.remove(server);
        }
        Ok(())
    }

    fn offered(&self) -> MutexGuard<'_, HashMap<ServerAddress, HostKey>> {
        self.offered.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
