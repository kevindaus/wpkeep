use async_trait::async_trait;

use super::{Result, SecretBytes, SiteId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultStatus {
    Ready,
    Locked,
    Absent,
}

/// The operating system's credential store. It holds one encryption key per
/// site. There is no way to list entries, so a mistake elsewhere cannot
/// collect every key.
#[async_trait]
pub trait CredentialVault: Send + Sync {
    async fn status(&self) -> VaultStatus;
    async fn put(&self, site: SiteId, key: SecretBytes) -> Result<()>;
    /// Fails with `CREDENTIAL_NOT_FOUND` when there is no entry.
    async fn get(&self, site: SiteId) -> Result<SecretBytes>;
    /// Succeeds when the entry is already gone.
    async fn delete(&self, site: SiteId) -> Result<()>;
}
